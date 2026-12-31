//! The sandbox's content (M1 A4): the shared pack, read through the platform's IO thread, and
//! what the asset server loads from it, uploaded to the renderer.
//!
//! Assets are named by ID only (rule R5): the character is [`CHARACTER`], the mannequin's ID
//! from its sidecar (`content/samples/mannequin.glb.meta`), or the one the scene asks for
//! (`--look-dev`'s VRM, a playable kind's mesh: [`crate::playable`]). The asset server loads it with the
//! materials its slots name and their textures, dependencies first, and hands each to
//! [`GpuAssets`], which uploads it with the renderer's own calls and keeps the renderer's handles
//! by asset ID: a material's textures and a mesh's materials resolve through what is already
//! uploaded. The mannequin's materials are embedded today; a sidecar that binds a slot to a
//! material document draws with that material and its textures the same way.
//!
//! With `--swatches` it loads the shader swatches' three materials too, by the IDs in
//! [`swatches::MATERIALS`], each with the maps it names ([`Content::swatch_materials`]); the
//! spheres they draw on are procedural. With `--materials` it loads the material layer samples'
//! five materials (M1 C7), by the IDs in [`layers::MATERIALS`], with the matcap and layer mask
//! they name ([`Content::layer_materials`]). With `--faces` it loads the face test head
//! ([`crate::faces::HEAD`], or with `--face-layout edges` [`crate::faces::EDGES_HEAD`]), whose
//! face slot the head's sidecar binds to a face material, which names an SDF face map, a face mask and an expression map: all of it cooked content
//! ([`Content::face_head`]); with `--hair-shadow-softness` or `--hair-transmission`, face and
//! hair materials upload with their bangs' shadow softened or their hair transmitting (M1 C8,
//! [`Content::override_materials`]), a copy of the cooked material edited. With `--hard-edges`
//! it loads the hard-edged outline sample
//! ([`outlines::HARD_EDGES`], [`Content::hard_edges`]).
//!
//! The zone's sky is the sky material [`SKY`] (`samples/sky.material.ron`), or the one the scene
//! asks for (`--look-dev`'s, [`lookdev::SKY`]), loaded with its cloud, cirrus, moon, star and
//! Milky Way maps ([`Content::sky_material`]).
//!
//! With `--environment` it loads the courtyard ([`environment::COURTYARD`]), whose slots its sidecar
//! binds to environment materials, which name a terminator band and a painted ground map
//! ([`Content::courtyard`]), and, where frames draw fog, its fog cards
//! ([`environment::FOG_CARDS`]), whose sidecars bind their slots to fog card materials, which
//! name the mist map ([`Content::fog_cards`]). With `--foliage` it loads the foliage samples, a
//! tree, a bush and a patch of grass ([`foliage::TREE`], [`foliage::BUSH`], [`foliage::GRASS`]; the tree
//! again with levels and a canopy proxy, [`foliage::TREE_LEVELS`]),
//! whose slots their sidecars bind to foliage materials, which name the cards' maps
//! ([`Content::foliage`]). With `--probes` it loads the arcade ([`environment::ARCADE`]) and the
//! courtyard's ambient probe grid ([`environment::PROBES`], M1 W5), which the renderer holds one
//! of: a new version replaces it there, and the scene takes its key hours ([`Content::probes`],
//! [`Content::probe_hours`]).
//!
//! What a game loads beside these, it holds itself ([`Content::hold`]): `game_combat`'s enemy and blade are
//! that, the enemy's mesh copied as it uploads since its held pose derives from it ([`Content::keep_mesh_copy`]).
//!
//! With `--look-dev` it loads the town's plants ([`lookdev::Plant`]), whose sidecars bind theirs to the
//! look-dev foliage materials, and its far mountains ([`lookdev::MOUNTAINS`], whose sidecars bind them to the
//! mountains' environment material; [`Content::town`]), the courtyard's fog cards, and the character's
//! playable kind: its rig and skeleton, which stay on the CPU, kept by the kind ([`Content::load_playable`],
//! [`Content::rig_of`]). The town itself is a zone ([`lookdev::TOWN_ZONE`]), which the scene streams
//! ([`crate::scene::ZoneStage`]): this holds none of its cells' handles, only the means to load them
//! ([`Content::open_zone`]).
//!
//! With `--stage` or `--look-dev` it keeps a copy of the character's mesh, from which the stage
//! derives the character without its pedestal and the look-dev stage its held pose
//! ([`Content::keep_character_mesh`]): the server keeps no mesh's bytes once uploaded.
//!
//! A new renderer (device loss, a quality-tier change) gets everything again through
//! [`Content::renderer_rebuilt`]: the server sends every asset back through its upload queue,
//! reading meshes and textures from the pack again.
//!
//! Hot reload (M1 A8; `dev` builds remount the pack when a cook rewrites it,
//! `Content::remount`) sends a new version of a loaded asset through the same queue, for the
//! same slot at a higher generation: [`GpuAssets`] replaces what the renderer holds in place, so
//! the handles the scene draws with stay valid. A texture is uploaded anew and the materials
//! that bind it come again to be rebound; a material rewrites its slot; a mesh replaces its
//! streams under its handle, which starts its instances over in their bind pose, so the scene
//! sends their poses again in the frame that happens ([`Content::take_meshes_replaced`],
//! `Scene::follow_content`). A new version of the look-dev character's mesh, rig or skeleton holds
//! the character anew ([`Content::take_character_changed`]). What the stage and the rim rig made from
//! the character's mesh are replaced with it, so they're as new as it is
//! ([`crate::studio::CharacterCopies`]).
//!
//! In `dev` builds the server reads packs through live link's source (M1 A9,
//! `sapphire_livelink::LivePacks`), which serves packs pushed from the desktop in place of the
//! platform's; a pushed pack is remounted the same way (`Content::apply_pack`).
//!
//! Every other build is a shipping build's mount (M4 P1): [`Content::new`] reads the release manifest at the
//! content's root (`release.smanifest`, which every cook writes) and holds the server to it, so a pack it
//! doesn't name, or whose bytes aren't the ones it names, fails to mount. Its signature isn't checked here: an
//! install's own manifest came with the app or was checked by what installed it.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::io;
#[cfg(feature = "dev")]
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc;

use sapphire_anim::{ArchivedClip, ArchivedSkeleton, Clip, GraphProgram, HeroineClearance, Skeleton};
#[cfg(feature = "dev")]
use sapphire_anim::{ClipSource, GraphBindError, GraphBinding};
use sapphire_assets::cue::Cue;
use sapphire_assets::effect_sheet::EffectSheet;
use sapphire_assets::effects::Effects;
use sapphire_assets::font::{FONTS_PACK, Font, FontChains};
#[cfg(not(feature = "dev"))]
use sapphire_assets::manifest;
#[cfg(any(not(feature = "dev"), feature = "tools"))]
use sapphire_assets::manifest::Manifest;
use sapphire_assets::material::{AlignedVec, ArchivedMaterial, Material, MaterialFamily, WaterParams};
use sapphire_assets::mesh::{ArchivedMesh, ArchivedSlotMaterial, Mesh};
use sapphire_assets::mix::Mix;
use sapphire_assets::motion::Motion;
use sapphire_assets::mouth::MouthCurve;
use sapphire_assets::pack;
use sapphire_assets::probes::{ArchivedProbeGrid, ProbeGrid};
use sapphire_assets::ragdoll::CookedRagdoll;
use sapphire_assets::reflections::ReflectionProbes;
use sapphire_assets::rig::{ArchivedCharacterRig, CharacterRig};
use sapphire_assets::score::Score;
use sapphire_assets::sound::{AUDIO_PACK, Sound};
use sapphire_assets::texture::AtlasTop;
use sapphire_assets::texture::TextureTail;
use sapphire_assets::texture_level::TextureLevel;
use sapphire_assets::ui::{UI_PACK, UiDocument};
use sapphire_assets::variant::{ArchivedVariant, Variant};
use sapphire_assets::voice::{self, VoiceLines};
use sapphire_assets::{
    Asset, AssetBudgets, AssetId, AssetKind, AssetServer, AssetSlot, AssetStats, CpuResident, Handle,
    LoadError, LoadPriority, LoadState, MountError, MountState, NamedAsset, PackFile, PackSource, ReadDone,
    TextureAsset, Unloaded, Upload, UploadError,
};
#[cfg(any(feature = "dev", feature = "tools"))]
use sapphire_assets::{AssetChange, RemountReport};
use sapphire_dialogue::Dialogue;
#[cfg(feature = "dev")]
use sapphire_livelink::protocol::PackOutcome;
#[cfg(feature = "dev")]
use sapphire_livelink::{LivePacks, PushedPack};
use sapphire_math::{Mat4, Quat, Vec3};
use sapphire_moves::Playable;
use sapphire_platform::{AppInitError, Host, IoFile, IoPriority, IoThread, Os, ReadError};
use sapphire_render::quality::QualityTier;
use sapphire_render::texture::GpuTexture;
use sapphire_render::{
    MaterialHandle, MeshHandle, PipelineInventory, RaiseStaging, ReflectionProbesHandle, Renderer,
    StreamedTops, VariantSlot, WarmUpProgress, WarmUpRequest, WaterFall, WaterFalls, WaterHandle, WaterInfo,
    WaterLook, WaterSurface, Weather, texture_streams,
};
use sapphire_rhi::GpuContext;
use sapphire_time::Stopwatch;
use sapphire_timeline::Timeline;
use sapphire_vfx::EffectLibrary;

use crate::LOG_TARGET;
use crate::anim_graph::{ClipTable, MAX_HELD_CLIPS};
use crate::environment;
#[cfg(feature = "samples")]
use crate::faces::FaceLayout;
#[cfg(feature = "samples")]
use crate::foliage::{self, FoliageMeshes, FoliageView};
#[cfg(feature = "samples")]
use crate::layers;
use crate::lookdev::{self, Plant, TownMeshes};
use crate::material_overrides::MaterialOverrides;
#[cfg(feature = "samples")]
use crate::outlines;
use crate::playable::{PlayableLook, WornPart};
use crate::ragdolls::{MeshBody, RagdollDriver};
use crate::rims::{self, RimRigMeshes};
use crate::scene;
use crate::studio::{self, CharacterCopies, StudioMeshes};
#[cfg(feature = "samples")]
use crate::swatches::{self, SWATCHES};
use crate::terrain::{GroundBuild, ZoneGround, ZoneTerrain};
use crate::texture_levels::{
    TextureLevelState, TextureLevels, TextureLowers, TextureStreaming, TextureStreamingStats,
};
use crate::vfx::LoadedAtlas;
use crate::water::{TwinBody, UnderLook};
use sapphire_loc::StringTable;
use sapphire_look::water::ShoreMap;
use sapphire_world::effects::WorldEffects;
use sapphire_world::field::FieldCellStats;
use sapphire_world::shed::Shedding;
use sapphire_world::streaming::{StreamBudget, StreamPace, StreamSettings, Streamer};
use sapphire_world::weather::WeatherSystem;
use sapphire_zone::water::{
    ArchivedWaterKind, ArchivedWaterShape, WaterShape, WaterSurface as ZoneWaterSurface,
};
use sapphire_zone::{
    ArchivedZone, ArchivedZonePresentation, CookedWaterVolume, Foliage, ScatterSet, WaterMesh, Zone,
};

use crate::zone_field::{ZoneField, shed_effects};

/// The pack string tables go in.
const LOC_PACK: &str = "loc";

/// `content/fonts/ui.fontchains.ron`: every font a screen may need.
pub const FONT_CHAINS: AssetId = sapphire_assets::font::UI_FONT_CHAINS;
/// `content/loc/en.locale.ron` and `content/loc/ja.locale.ron`.
pub const LOCALES: [AssetId; 2] = [
    AssetId::from_text("536862fe-0efd-4937-a7c4-25c9b0652f62"),
    AssetId::from_text("ef0a6207-aa10-4499-8e64-2e089c4f8b3c"),
];

/// The languages the content voices (M6 U11), in the order the settings' Voice language row steps them, the base
/// first: each one's lines, cues and sounds are its own pack, `vo_<locale>` ([`voice::pack_name`]). Every one but
/// [`BASE_VOICE_LANGUAGE`] is an optional group of the release (M6 U13b, [`voice::optional_group`]), which an
/// install may not hold: [`Content::load_voice_lines`] mounts only the base's pack and the chosen language's
/// ([`Content::set_voice_language`]), if the install holds it.
pub const VOICE_LANGUAGES: [&str; 2] = [voice::BASE_LOCALE, "ja"];

/// The voice language the base install always holds (M6 U13a, m6-plan §3's "Voice languages"), which speaks a
/// line the chosen voice language lacks: English, the language every line is written and recorded in first.
pub const BASE_VOICE_LANGUAGE: &str = VOICE_LANGUAGES[0];

/// What loading screens hands back, as plain data ([`Content::load_screens`]).
pub struct ScreenAssets {
    /// The documents, in the order they were asked for.
    pub documents: Vec<UiDocument>,
    pub tables: Vec<StringTable>,
    /// Each font as it's cooked: its file, its baseline shift and, for a display face, its field.
    pub fonts: Vec<Font>,
}

/// The pack the sandbox's content ships in.
const PACK: &str = "shared";

/// A live push names a physical part, while a disk remount names the pack itself.
#[cfg(feature = "dev")]
fn check_stock_inputs(locked: bool, name: &str) -> Result<(), MountError> {
    if locked && pack::pack_of_part(name).0 == PACK {
        return Err(MountError::BoundToStockFight(name.to_owned()));
    }
    Ok(())
}

/// The sample character: the cooked mannequin (`samples/mannequin.glb`), by its sidecar's ID.
pub const CHARACTER: AssetId = AssetId::from_text("8659a15c-d588-4cb6-b757-deb86adf26a1");
/// The sandbox's sky: the sky material `samples/sky.material.ron`, by its sidecar's ID.
pub const SKY: AssetId = AssetId::from_text("22d0ccf1-d03c-4387-a00f-42891c86866f");

/// Shared wait budget for each batch of screen assets, sheets, layout cells or CPU-only zone data.
const BATCH_WAIT: std::time::Duration = std::time::Duration::from_secs(30);
/// The longest a counting walk's update waits for one read or decode in flight ([`Content::set_stream_pace`]).
const LANDS_WITHIN: std::time::Duration = std::time::Duration::from_secs(30);

/// What warms up off the frame from [`Content::update`]: what a zone coming next draws through
/// ([`Content::queue_zone_prewarm`]), or what a load left for after its screen ([`Content::warm_after_load`]).
struct OffFrameWarm {
    /// The zone pack it's for, or `None` for a load's.
    pack: Option<String>,
    inventory: PipelineInventory,
    /// The renderer's request, once asked.
    request: Option<WarmUpRequest>,
}

/// The platform's IO thread, serving the asset server's pack reads.
struct PlatformPacks(Arc<IoThread>);

impl PackSource for PlatformPacks {
    fn open(&self, name: &str) -> io::Result<(PackFile, u64)> {
        let (file, len) = self.0.open(&pack::file_name(name)).map_err(io::Error::other)?;
        Ok((PackFile(u64::from(file.to_raw())), len))
    }

    fn close(&self, file: PackFile) {
        if let Ok(raw) = u32::try_from(file.0) {
            self.0.close(IoFile::from_raw(raw));
        }
    }

    fn read(&self, file: PackFile, offset: u64, len: usize, priority: LoadPriority, done: ReadDone) {
        let priority = match priority {
            LoadPriority::Critical => IoPriority::Critical,
            LoadPriority::High => IoPriority::High,
            LoadPriority::Normal => IoPriority::Normal,
            LoadPriority::Prefetch => IoPriority::Prefetch,
        };
        let Ok(raw) = u32::try_from(file.0) else {
            return done(Err(io::Error::other("not a file this source opened")));
        };
        self.0.read(
            IoFile::from_raw(raw),
            offset,
            len,
            priority,
            Box::new(move |result| {
                done(result.map_err(|error| match error {
                    ReadError::Io(error) => error,
                    other => io::Error::other(other),
                }))
            }),
        );
    }
}

/// What the renderer holds of an uploaded asset: the slot and generation it was uploaded for,
/// and the renderer's object.
pub(crate) struct Held<T> {
    slot: AssetSlot,
    generation: u32,
    pub(crate) object: T,
}

/// Which version of a sea's coast the renderer took (M6 H2): its slot and generation, as the coast is held.
type CoastVersion = (AssetSlot, u32);

/// A cast can have one late mesh read in flight. Dropping the cast cancels its interest.
pub(crate) struct MeshCopyRead {
    slot: AssetSlot,
    generation: u32,
    start: Stopwatch,
    result: mpsc::Receiver<Result<Mesh, LoadError>>,
}

/// A mesh on the renderer, with its bounds, and its canopy proxy's (M6 G5) if it has one.
#[derive(Clone, Copy)]
struct GpuMesh {
    handle: MeshHandle,
    field: bool,
    bounds: [[f32; 3]; 2],
    canopy: Option<[[f32; 3]; 2]>,
}

/// Keep the original slot numbers, including embedded materials. A variant follows its base
/// through in-place reloads and substitutes only the slots it overrides or hides.
enum MeshMaterials {
    Base(Vec<Option<AssetId>>),
    Variant { base: MeshHandle, edits: HashMap<usize, Option<AssetId>> },
}

impl MeshMaterials {
    fn visible(mesh: MeshHandle, all: &HashMap<MeshHandle, Self>) -> impl Iterator<Item = AssetId> + '_ {
        let (base, edits) = match all.get(&mesh) {
            Some(Self::Variant { base, edits }) => (all.get(base), Some(edits)),
            base => (base, None),
        };
        let slots = match base {
            Some(Self::Base(slots)) => slots.as_slice(),
            _ => &[],
        };
        slots.iter().enumerate().filter_map(move |(index, material)| {
            *edits.and_then(|edits| edits.get(&index)).unwrap_or(material)
        })
    }
}

/// What the renderer holds of loaded assets, by asset ID.
struct GpuAssets {
    /// Textures, each from its tail's top up to the levels above it raised so far (M5 M4).
    textures: HashMap<AssetId, Held<GpuTexture>>,
    /// The bytes of [`Self::textures`], against the zone texture pool's budget (spec §3.4).
    texture_bytes: u64,
    /// What's wanted of the textures' levels above their tails, and held of them (M5 M4).
    levels: TextureLevels,
    materials: HashMap<AssetId, Held<MaterialHandle>>,
    /// The textures each material binds, which [`Self::levels`] counts, each with whether its slot never
    /// streams (`sapphire_render::texture_streams`, M5 M5).
    material_textures: HashMap<AssetId, Vec<(AssetId, bool)>>,
    /// Meshes, with their bounds.
    meshes: HashMap<AssetId, Held<GpuMesh>>,
    /// Costume and skin variants (M6 W19), each a mesh on the renderer over its base's
    /// (`Renderer::upload_mesh_variant`).
    variants: HashMap<AssetId, Held<MeshHandle>>,
    /// The parts each variant on the renderer attaches (M6 W19b), by the variant's mesh: what the scene holds on the
    /// character's joints while it draws in that look ([`Content::parts_of`]).
    variant_parts: HashMap<MeshHandle, Box<[WornPart]>>,
    /// Each variant's mesh a new version replaced (hot reload, M6 W19b), the old with the new, in order, since
    /// [`Content::take_replaced_looks`] last asked: the old one is freed, so whatever drew it draws the new one.
    replaced_looks: Vec<(MeshHandle, MeshHandle)>,
    /// The material assets each mesh on the renderer binds in its slots: what holding a mesh's textures
    /// whole holds ([`Content::keep_textures_whole`], M5 M5).
    mesh_materials: HashMap<MeshHandle, MeshMaterials>,
    /// The character's ID, whose mesh [`Self::character_mesh`] copies.
    character: AssetId,
    /// A copy of the character's mesh as last uploaded, while one is wanted.
    character_mesh: Option<Mesh>,
    keep_character: bool,
    /// A copy of each mesh a caller asked to keep ([`Content::keep_mesh_copy`]) as last uploaded, which what
    /// it derives is made from: the server keeps no bytes of what it has uploaded.
    kept_meshes: Vec<(AssetId, Option<Mesh>)>,
    /// A mesh was replaced in place since [`Content::take_meshes_replaced`] last asked.
    meshes_replaced: bool,
    /// What the materials it uploads change (`--hair-shadow-softness`, `--hair-transmission`).
    overrides: MaterialOverrides,
    /// What makes copies of its own of what it uploads ([`UploadWatcher`]).
    watcher: Option<Box<dyn UploadWatcher>>,
    /// What the stage and the rim rig made of the character on this renderer.
    copies: CharacterCopies,
    /// A new version of the character has replaced the stage's copies, since the scene last asked.
    studio_replaced: bool,
    /// The probe grid the renderer holds (it holds one), by its ID, as its key hours.
    probe_grid: Option<(AssetId, Held<Vec<f32>>)>,
    /// The grid the stage wants on the renderer: the zone on stage's, or the courtyard's (`--probes`). Another
    /// grid uploaded waits aside in the server, which keeps a grid's bytes: a zone coming next's, which a trip's
    /// arrival puts on ([`Content::arrive_in_zone`], M5 M6).
    wanted_grid: Option<AssetId>,
    /// Every grid uploaded, by ID: its slot and version, which one put on from its bytes is held by.
    grids: HashMap<AssetId, (AssetSlot, u32)>,
    /// The wanted grid's version the renderer refused as it was put on: not tried again, a later one is.
    refused_grid: Option<(AssetSlot, u32)>,
    /// Every set of reflection probes uploaded, by ID, as its handle on the renderer and its key hours (M5 L3).
    /// The renderer keeps their texels, which the server doesn't. Since M6 E4 that's the zone on stage's alone, but
    /// for the trip's wipe that brings the next: a zone coming next asks for none until a trip arrives in it, and
    /// the arrival lets the last zone's go ([`Content::arrive_in_zone`]).
    reflections: HashMap<AssetId, Held<(ReflectionProbesHandle, Vec<f32>)>>,
    /// The set the stage wants shown, the zone on stage's, or none.
    wanted_reflections: Option<AssetId>,
    /// The set shown, as the renderer was last told.
    shown_reflections: Option<AssetId>,
    /// The version of a set the renderer refused to show: it isn't shown again until the zone is opened again, a later
    /// version is.
    refused_reflections: Option<(AssetSlot, u32)>,
    /// The wanted set is shown under a cover when it comes, made over frames (M6 E4): a trip's arrival, under its
    /// wipe. A set nothing covers (a zone's stand, the first frame drawn with it stood up; a new version) is
    /// whole on its first frame.
    covered_show: bool,
    /// The renderer's set shown was whole as of this update, every probe composed since it was shown
    /// ([`Renderer::reflection_probes_whole`]).
    reflections_whole: bool,
    /// Sets of reflection probes unloaded, for the next [`Self::free_stale`].
    stale_reflections: Vec<ReflectionProbesHandle>,
    /// Every water body's surface uploaded (`.swater`, M6 W3b), by ID, as its handle on the renderer.
    water: HashMap<AssetId, Held<WaterHandle>>,
    /// A visible surface replaced by a cook stays on screen until its new zone rows are ready.
    previous_water: HashMap<AssetId, WaterHandle>,
    /// How the zone on stage draws each of its bodies, by its surface's ID: its material's ID, its reflection
    /// probe, its margin onto land, a river's falls and where its current comes to rest, and whether it's frozen
    /// (M6 V6), from its presentation and simulation. A body draws with its material once that's uploaded, the
    /// renderer's own look until then ([`Self::follow_water_looks`]).
    water_looks: HashMap<AssetId, BodyLook>,
    /// A water material uploaded, or the zone's water changed, since [`Content::update`] last looked: the water
    /// twin's bodies are read again (M6 H1a).
    water_changed: bool,
    /// Water surfaces unloaded, for the next [`Self::free_stale`].
    stale_water: Vec<WaterHandle>,
    /// The zone on stage's sea and how it draws (M6 H1b), which [`Self::follow_sea`] puts on the renderer.
    zone_sea: Option<(ZoneSea, SeaDraw)>,
    /// The sea on the renderer, with which version of its coast it took (M6 H2: its slot and generation, none
    /// without one, so a hot reload's new coast uploads it again), and its handle unless its upload failed.
    sea: Option<(ZoneSea, SeaDraw, Option<CoastVersion>, Option<WaterHandle>)>,
    /// Each sea's coast uploaded (its `.swater`, M6 H2), by ID: its info texture, which the sea's grid draws and
    /// the twin reads.
    coasts: HashMap<AssetId, Held<Arc<ShoreMap>>>,
    /// Meshes and materials of assets unloaded, for the next [`Self::free_stale`].
    stale_meshes: Vec<MeshHandle>,
    stale_materials: Vec<MaterialHandle>,
    /// Where a trip's arrival has got in giving the mesh pool's room back (M5 D9).
    give_back: GiveBack,
}

/// Where a trip's arrival has got in giving the renderer's mesh pool back what the last zone held
/// ([`Content::meshes_given_back`], M5 D9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum GiveBack {
    /// Nothing asked: no trip is arriving, or its pool is given back.
    #[default]
    Idle,
    /// A zone arrived: what the last zone held is freed at the next update, which asks for the pool's
    /// compaction after it.
    Arrived,
    /// Asked of the renderer, which compacts until the pool is at its floor. Each update asks again,
    /// since what it uploads may grow the pool past its floor while the trip waits for its first cells.
    Asked { at_floor: bool },
}

impl GpuAssets {
    fn check_field_meshes(&self, meshes: &[Handle<Mesh>]) -> Result<(), String> {
        for (index, mesh) in meshes.iter().enumerate() {
            let id = mesh.id();
            if !self.meshes.get(&id).is_some_and(|held| held.object.field) {
                return Err(format!("foliage `kinds[{index}].model`: {id} cannot draw in the field"));
            }
        }
        Ok(())
    }

    /// Nothing uploaded yet, for `character`, whose mesh is copied while one is wanted.
    fn new(character: AssetId, keep_character: bool) -> Self {
        Self {
            textures: HashMap::new(),
            texture_bytes: 0,
            levels: TextureLevels::default(),
            materials: HashMap::new(),
            material_textures: HashMap::new(),
            meshes: HashMap::new(),
            variants: HashMap::new(),
            variant_parts: HashMap::new(),
            replaced_looks: Vec::new(),
            mesh_materials: HashMap::new(),
            character,
            character_mesh: None,
            keep_character,
            kept_meshes: Vec::new(),
            meshes_replaced: false,
            overrides: MaterialOverrides::default(),
            watcher: None,
            copies: CharacterCopies::default(),
            studio_replaced: false,
            probe_grid: None,
            wanted_grid: None,
            refused_grid: None,
            grids: HashMap::new(),
            reflections: HashMap::new(),
            wanted_reflections: None,
            shown_reflections: None,
            refused_reflections: None,
            covered_show: false,
            reflections_whole: true,
            stale_reflections: Vec::new(),
            previous_water: HashMap::new(),
            water: HashMap::new(),
            water_looks: HashMap::new(),
            water_changed: false,
            stale_water: Vec::new(),
            zone_sea: None,
            sea: None,
            coasts: HashMap::new(),
            stale_meshes: Vec::new(),
            stale_materials: Vec::new(),
            give_back: GiveBack::Idle,
        }
    }

    /// Moves a trip's giving back along, after this update's frees and uploads: the frees of the zone
    /// left reach the renderer on the update after the arrival, and the frame that update prepares
    /// retires them before it compacts.
    fn follow_give_back(&mut self, renderer: &mut Renderer) {
        match self.give_back {
            GiveBack::Idle => return,
            GiveBack::Arrived => self.give_back = GiveBack::Asked { at_floor: false },
            // As of the frame last prepared, with what this update uploaded: the frees it sees retired.
            GiveBack::Asked { .. } => {
                self.give_back = GiveBack::Asked { at_floor: renderer.meshes_at_floor() }
            }
        }
        renderer.compact_meshes();
    }

    /// Lets go of what's held for any slot `live` no longer says is: this renderer was set aside while a
    /// new one was tried, and only the new one heard of what the server unloaded meanwhile. What it
    /// unloaded and loaded again is in another slot, whose unload wouldn't free the copy held for this one.
    fn take_stale(&mut self, live: impl Fn(AssetSlot) -> bool) {
        self.levels.take_stale(&live);
        let (texture_bytes, levels) = (&mut self.texture_bytes, &mut self.levels);
        self.textures.retain(|&id, held| {
            let kept = live(held.slot);
            if !kept {
                *texture_bytes -= held.object.bytes();
                levels.tail_unloaded(id);
            }
            kept
        });
        let (stale_materials, levels) = (&mut self.stale_materials, &mut self.levels);
        let material_textures = &mut self.material_textures;
        self.materials.retain(|&id, held| {
            let kept = live(held.slot);
            if !kept {
                stale_materials.push(held.object);
                for (texture, whole) in material_textures.remove(&id).into_iter().flatten() {
                    levels.unbind(texture, whole);
                }
            }
            kept
        });
        let (stale_meshes, mesh_materials, variant_parts) =
            (&mut self.stale_meshes, &mut self.mesh_materials, &mut self.variant_parts);
        self.meshes.retain(|_, held| {
            let kept = live(held.slot);
            if !kept {
                stale_meshes.push(held.object.handle);
                mesh_materials.remove(&held.object.handle);
            }
            kept
        });
        for (id, copy) in &mut self.kept_meshes {
            if !self.meshes.contains_key(id) {
                *copy = None;
            }
        }
        self.variants.retain(|_, held| {
            let kept = live(held.slot);
            if !kept {
                stale_meshes.push(held.object);
                mesh_materials.remove(&held.object);
                variant_parts.remove(&held.object);
            }
            kept
        });
        let stale_reflections = &mut self.stale_reflections;
        self.reflections.retain(|_, held| {
            let kept = live(held.slot);
            if !kept {
                stale_reflections.push(held.object.0);
            }
            kept
        });
        if self.shown_reflections.is_some_and(|id| !self.reflections.contains_key(&id)) {
            self.shown_reflections = None;
        }
        let stale_water = &mut self.stale_water;
        self.water.retain(|_, held| {
            let kept = live(held.slot);
            if !kept {
                stale_water.push(held.object);
            }
            kept
        });
        self.coasts.retain(|_, held| live(held.slot));
    }

    /// Frees what's been let go of, on the renderer it's held on.
    fn free_stale(&mut self, renderer: &mut Renderer) {
        for mesh in self.stale_meshes.drain(..) {
            renderer.free_mesh(mesh);
        }
        for material in self.stale_materials.drain(..) {
            renderer.free_material(material);
        }
        // A shown set is hidden as it goes, and the next to show goes on with `follow_wanted_reflections`.
        for probes in self.stale_reflections.drain(..) {
            renderer.free_reflection_probes(probes);
        }
        for water in self.stale_water.drain(..) {
            renderer.free_water(water);
        }
    }

    /// Gives each water body on the renderer the look the zone on stage names for it: its material once that's
    /// uploaded, its probe and its margin (M6 W3b). A few bodies a zone, so each update sets them all.
    fn follow_water_looks(&self, renderer: &mut Renderer) {
        for (id, held) in &self.water {
            let handle = self.previous_water.get(id).copied().unwrap_or(held.object);
            let (look, order) = self.water_look(*id);
            renderer.set_ordered_water_look(handle, look, order);
        }
    }

    /// Puts the zone on stage's sea on the renderer, or takes the last one off, and gives it its look (M6 H1b): its
    /// material once that's uploaded, its probe and its margin; again with its coast's info texture once that's in,
    /// and once more with each new version of it (M6 H2, a hot reload). A sea whose upload fails is logged once and
    /// draws nothing.
    fn follow_sea(&mut self, renderer: &mut Renderer) {
        let held = self.sea.as_ref().map(|&(sea, draw, coast, _)| (sea, draw, coast));
        let coast_of = |sea: &ZoneSea| sea.coast.and_then(|id| self.coasts.get(&id));
        let version = |coast: &Held<Arc<ShoreMap>>| (coast.slot, coast.generation);
        let wanted = self.zone_sea.map(|(sea, draw)| (sea, draw, coast_of(&sea).map(version)));
        if held != wanted {
            if let Some((_, _, _, Some(handle))) = self.sea.take() {
                renderer.free_water(handle);
            }
            self.sea = self.zone_sea.map(|(sea, draw)| {
                let look = self.sea_look(&sea);
                let coast = coast_of(&sea);
                let uploaded = match draw {
                    SeaDraw::Grid => {
                        renderer.upload_sea(sea.height, coast.map(|held| coast_info(&held.object)), look)
                    }
                    SeaDraw::Plane => {
                        let (vertices, indices) = sea_plane(sea.height);
                        renderer.upload_water(plane_surface(sea.height, &vertices, &indices), look)
                    }
                };
                let handle = uploaded
                    .inspect_err(
                        |error| tracing::error!(target: LOG_TARGET, %error, "the zone's sea can't be drawn"),
                    )
                    .ok();
                (sea, draw, coast.map(version), handle)
            });
        }
        if let Some((sea, _, _, Some(handle))) = &self.sea {
            renderer.set_water_look(*handle, self.sea_look(sea));
        }
    }

    /// How the sea `sea` draws: shown, with its material once uploaded.
    fn sea_look(&self, sea: &ZoneSea) -> WaterLook {
        let material =
            sea.material.and_then(|material| self.materials.get(&material)).map(|held| held.object);
        WaterLook {
            material,
            probe: sea.probe,
            shore_margin: sea.shore_margin,
            shown: true,
            ..WaterLook::default()
        }
    }

    /// How the body `id` draws: shown if it's the zone on stage's, with that zone's look; unshown if it's the
    /// zone a trip is bringing's, until the arrival hands its looks over (M6 W3b).
    fn water_look(&self, id: AssetId) -> (WaterLook, u32) {
        let look = self.water_looks.get(&id).copied();
        let BodyLook { material, probe, shore_margin, falls, rest, frozen, order } = look.unwrap_or_default();
        let material = material.and_then(|material| self.materials.get(&material)).map(|held| held.object);
        (WaterLook { material, probe, shore_margin, shown: look.is_some(), falls, rest, frozen }, order)
    }

    /// Nothing uploaded, for a new renderer, which is told what this one was: the server sends it
    /// every asset again, and a material changed by the command line has to be changed again.
    fn for_new_renderer(&self) -> Self {
        Self {
            overrides: self.overrides,
            watcher: self.watcher.as_ref().map(|watcher| watcher.for_new_renderer()),
            levels: self.levels.for_new_renderer(),
            kept_meshes: self.kept_meshes.iter().map(|(id, _)| (*id, None)).collect(),
            wanted_grid: self.wanted_grid,
            wanted_reflections: self.wanted_reflections,
            water_looks: self.water_looks.clone(),
            zone_sea: self.zone_sea,
            ..Self::new(self.character, self.keep_character)
        }
    }

    /// A face or hair changed by `--hair-shadow-softness` or `--hair-transmission` (M1 C8), as a
    /// copy, edited and read back. `None` for a material they leave as it is.
    fn overridden(&self, material: &ArchivedMaterial) -> Result<Option<AlignedVec>, UploadError> {
        if self.overrides.is_empty() {
            return Ok(None);
        }
        let mut copy = material.to_material()?;
        Ok(self.overrides.apply(&mut copy).then(|| copy.to_cooked()).transpose()?)
    }

    /// Uploads one asset the server hands over, resolving its references through what is
    /// already uploaded (the server uploads dependencies first). An asset this renderer already
    /// holds for the same slot at the same generation is kept as it is: the server re-sends
    /// everything after a renderer change, which [`Content::keep_renderer`] undoes. One it holds
    /// at an older generation is a new version (hot reload), replaced in place.
    fn upload(
        &mut self,
        upload: Upload<'_>,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<(), UploadError> {
        let (id, slot, generation) = (upload.id(), upload.slot(), upload.generation());
        if upload.kind() == AssetKind::Texture {
            if self.textures.get(&id).is_some_and(|held| held.slot == slot && held.generation >= generation) {
                return Ok(());
            }
            // The texture as its tail, which rises as its levels arrive (M5 M4).
            let tail = TextureTail::from_ktx2(upload.bytes())?;
            if tail.above > 0
                && let Some(held) = self.textures.get_mut(&id).filter(|held| held.slot == slot)
                && (held.object.whole(), held.object.above()) == (tail.whole(), tail.above)
            {
                // A new version of a split texture of the same shape, written in place: the levels above
                // stay, and are sent again only if they changed. A whole texture is replaced, as ever.
                renderer.rewrite_texture_tail(id, &held.object, &tail)?;
                held.generation = generation;
                return Ok(());
            }
            let object = GpuTexture::upload_tail(gpu, &tail, "texture asset")?;
            self.texture_bytes += object.bytes();
            if let Some(old) = self.textures.insert(id, Held { slot, generation, object }) {
                self.texture_bytes -= old.object.bytes();
                // Another shape: the materials binding it come again, and its levels are asked for again.
                self.levels.reshaped(id);
            }
        } else if let Some(level) = upload.get::<TextureLevel>() {
            let texture = self.textures.get(&level.texture()).map(|held| &held.object);
            self.levels.arrive(upload, level, texture, renderer)?;
        } else if let Some(material) = upload.get::<Material>() {
            if self.materials.get(&id).is_some_and(|held| held.slot == slot && held.generation >= generation)
            {
                return Ok(());
            }
            let overridden = self.overridden(material)?;
            let material = match &overridden {
                Some(bytes) => Material::read(bytes)?,
                None => material,
            };
            let textures = &self.textures;
            let resolve = |texture| textures.get(&texture).map(|held| &held.object);
            let old = self.materials.get(&id).filter(|held| held.slot == slot).map(|held| held.object);
            let object = if let Some(watcher) = &mut self.watcher {
                let prepared = renderer.upload_material(material, resolve)?;
                let mut adoptions: Vec<_> = old.into_iter().map(|old| (old, prepared)).collect();
                let staged = (|| {
                    adoptions.extend(watcher.prepare_material(id, generation, material, &resolve, renderer)?);
                    renderer.adopt_materials(&adoptions)?;
                    Ok::<_, UploadError>(())
                })();
                if let Err(error) = staged {
                    watcher.discard_material(renderer);
                    renderer.free_material(prepared);
                    return Err(error);
                }
                watcher.commit_material();
                old.unwrap_or(prepared)
            } else if let Some(old) = old {
                renderer.update_material(old, material, resolve)?;
                old
            } else {
                renderer.upload_material(material, resolve)?
            };
            if let Some(previous) = self.materials.insert(id, Held { slot, generation, object })
                && previous.object != object
            {
                renderer.free_material(previous.object);
            }
            let family = material.family;
            self.water_changed |= family == MaterialFamily::Water;
            let bound = (material.textures.iter().enumerate())
                .filter_map(|(slot, binding)| Some((binding.texture()?, !texture_streams(family, slot))))
                .collect::<Vec<_>>();
            for &(texture, whole) in &bound {
                self.levels.bind(texture, whole);
            }
            for (texture, whole) in self.material_textures.insert(id, bound).into_iter().flatten() {
                self.levels.unbind(texture, whole);
            }
        } else if let Some(mesh) = upload.get::<Mesh>() {
            if self.meshes.get(&id).is_some_and(|held| held.slot == slot && held.generation >= generation) {
                return Ok(());
            }
            // The copies kept of it come made with its decode, off the frame's thread (`keep_mesh_copy`); one made
            // here, for a read issued before it was asked for or a second copy of one mesh, counts as the frame's.
            let mut made = upload.take_mesh_copy();
            let mut copy_of = || made.take().map_or_else(|| mesh.to_mesh(), Ok);
            let mut copy = (id == self.character && self.keep_character).then(&mut copy_of).transpose()?;
            let kept_copy = self.kept_meshes.iter().any(|(kept, _)| *kept == id).then(copy_of).transpose()?;
            let materials = &self.materials;
            let resolve = |material| materials.get(&material).map(|held| held.object);
            let bounds = scene::mesh_bounds(mesh);
            let canopy = crate::zone_field::canopy_bounds(mesh);
            let old = self.meshes.get(&id).filter(|held| held.slot == slot).map(|held| held.object.handle);
            let derived =
                copy.is_some() && (self.copies.studio.is_some() || self.copies.rim_figure.is_some());
            let watched = id == self.character && self.watcher.is_some();
            let (handle, copies) = if !derived && !watched {
                // A single renderer replacement is already atomic and reuses embedded materials.
                let handle = if let Some(old) = old {
                    renderer.update_mesh(old, mesh, resolve)?;
                    old
                } else {
                    renderer.upload_mesh_with_slots(mesh, resolve)?
                };
                (handle, None)
            } else {
                let prepared = renderer.upload_mesh_with_slots(mesh, resolve)?;
                let copies = match copy
                    .as_mut()
                    .filter(|_| derived)
                    .map(|character| self.copies.prepare_character(character, resolve, renderer))
                    .transpose()
                {
                    Ok(copies) => copies,
                    Err(error) => {
                        renderer.free_mesh(prepared);
                        return Err(error);
                    }
                };
                let mut adoptions: Vec<_> = old.into_iter().map(|old| (old, prepared)).collect();
                if let Some(copies) = &copies {
                    adoptions.extend(copies.adoptions());
                }
                let staged = (|| {
                    if id == self.character
                        && let Some(watcher) = &mut self.watcher
                    {
                        adoptions.extend(watcher.prepare_character(generation, mesh, &resolve, renderer)?);
                    }
                    renderer.adopt_meshes(&adoptions)?;
                    Ok::<_, UploadError>(())
                })();
                if let Err(error) = staged {
                    if id == self.character
                        && let Some(watcher) = &mut self.watcher
                    {
                        watcher.discard_character(renderer);
                    }
                    if let Some(copies) = copies {
                        copies.discard(renderer);
                    }
                    renderer.free_mesh(prepared);
                    return Err(error);
                }
                (old.unwrap_or(prepared), copies)
            };
            let object = GpuMesh { handle, bounds, canopy, field: renderer.is_field_mesh(handle) };
            if let Some(previous) = self.meshes.insert(id, Held { slot, generation, object })
                && previous.object.handle != handle
            {
                renderer.free_mesh(previous.object.handle);
                self.mesh_materials.remove(&previous.object.handle);
            }
            let materials = mesh.materials.iter().map(|slot| match &slot.material {
                ArchivedSlotMaterial::Asset(material) => Some(*material),
                ArchivedSlotMaterial::Embedded(_) => None,
            });
            self.mesh_materials.insert(handle, MeshMaterials::Base(materials.collect()));
            self.meshes_replaced |= old.is_some();
            if let Some(copies) = copies {
                copies.commit(&mut self.copies, renderer);
                self.studio_replaced = self.copies.studio.is_some();
            }
            if id == self.character
                && let Some(watcher) = &mut self.watcher
            {
                watcher.commit_character();
            }
            if let Some(copy) = kept_copy
                && let Some((_, kept)) = self.kept_meshes.iter_mut().find(|(kept, _)| *kept == id)
            {
                *kept = Some(copy);
            }
            if copy.is_some() {
                self.character_mesh = copy;
            }
        } else if let Some(variant) = upload.get::<Variant>() {
            // A costume or skin variant (M6 W19): its base and materials came first, as its dependencies. A new
            // version (hot reload) is a new variant, the old one freed; its base's new version re-derives it on
            // the renderer.
            if self.variants.get(&id).is_some_and(|held| held.slot == slot && held.generation >= generation) {
                return Ok(());
            }
            let base = self.meshes.get(&variant.base).ok_or_else(|| {
                format!("the variant {id}'s base mesh {} isn't on the renderer", variant.base)
            })?;
            // Its parts (M6 W19b): static meshes of their own, uploaded as its dependencies, which the scene holds
            // on the character's joints while it draws in this look. The joint is checked against the kind's
            // skeleton as the look is worn (`Content::wear`).
            let mut parts = Vec::with_capacity(variant.attached.len());
            for (index, part) in variant.attached.iter().enumerate() {
                let mesh = self.meshes.get(&part.mesh).ok_or_else(|| {
                    format!(
                        "the variant {id}'s part `attached[{index}]`, mesh {}, isn't on the renderer",
                        part.mesh
                    )
                })?;
                let rotation = Quat::from_array(part.rotation.each_ref().map(|value| value.to_native()));
                let offset = Vec3::from_array(part.offset.each_ref().map(|value| value.to_native()));
                let socket = Mat4::from_rotation_translation(rotation.normalize(), offset);
                parts.push(WornPart {
                    mesh: mesh.object.handle,
                    joint: usize::from(part.joint.to_native()),
                    socket,
                });
            }
            let mut slots: Vec<(u32, VariantSlot)> = Vec::with_capacity(variant.materials.len());
            for entry in variant.materials.iter() {
                let material = self.materials.get(&entry.material).ok_or_else(|| {
                    format!("the variant {id}'s material {} isn't on the renderer", entry.material)
                })?;
                slots.push((entry.slot.to_native(), VariantSlot::Material(material.object)));
            }
            slots.extend(variant.hidden.iter().map(|slot| (slot.to_native(), VariantSlot::Hidden)));
            let handle = renderer.upload_mesh_variant(base.object.handle, &slots)?;
            let edits = variant
                .materials
                .iter()
                .map(|entry| (entry.slot.to_native() as usize, Some(entry.material)))
                .chain(variant.hidden.iter().map(|slot| (slot.to_native() as usize, None)))
                .collect();
            self.mesh_materials.insert(handle, MeshMaterials::Variant { base: base.object.handle, edits });
            self.variant_parts.insert(handle, parts.into_boxed_slice());
            if let Some(previous) = self.variants.insert(id, Held { slot, generation, object: handle }) {
                renderer.free_mesh(previous.object);
                self.mesh_materials.remove(&previous.object);
                self.variant_parts.remove(&previous.object);
                self.replaced_looks.push((previous.object, handle));
            }
        } else if let Some(grid) = upload.get::<ProbeGrid>() {
            // The renderer holds one grid, the one the stage wants: a new version (hot reload) replaces it there.
            if self.wanted_grid != Some(id)
                || self
                    .probe_grid
                    .as_ref()
                    .is_some_and(|(_, held)| held.slot == slot && held.generation >= generation)
            {
                self.grids.insert(id, (slot, generation));
                return Ok(());
            }
            if let Err(error) = renderer.set_probe_grid(Some(grid)) {
                // It took the last version off the renderer: the server keeps that one, and `follow_wanted_grid`
                // puts it back from its bytes.
                self.probe_grid = None;
                return Err(error.into());
            }
            self.grids.insert(id, (slot, generation));
            self.probe_grid = Some((id, Held { slot, generation, object: grid.key_hours().collect() }));
        } else if let Some(mesh) = upload.get::<WaterMesh>() {
            if mesh.kind == ArchivedWaterKind::Ocean {
                // A sea's coast (M6 H2): its info texture, held for `follow_sea` and the twin. A new version (hot
                // reload) replaces the old.
                if self.coasts.get(&id).is_some_and(|held| held.slot == slot && held.generation >= generation)
                {
                    return Ok(());
                }
                let info = &mesh.info;
                let map = ShoreMap::new(
                    info.origin.each_ref().map(|value| value.to_native()),
                    info.texel.to_native(),
                    (info.width.to_native(), info.height.to_native()),
                    info.texels.to_vec(),
                );
                if let Some(map) = map {
                    self.coasts.insert(id, Held { slot, generation, object: Arc::new(map) });
                    self.water_changed = true;
                }
                return Ok(());
            }
            // A body's drawn surface (M6 W3b), its look given by `follow_water_looks`. A new version (hot reload)
            // replaces the old.
            if self.water.get(&id).is_some_and(|held| held.slot == slot && held.generation >= generation) {
                return Ok(());
            }
            let vertices: Vec<[f32; 5]> = mesh
                .vertices
                .iter()
                .map(|vertex| {
                    let [x, y, z] = vertex.position.each_ref().map(|value| value.to_native());
                    let [u, v] = vertex.uv.each_ref().map(|value| value.to_native());
                    [x, y, z, u, v]
                })
                .collect();
            let indices: Vec<u32> = mesh.indices.iter().map(|index| index.to_native()).collect();
            let info = &mesh.info;
            let texels = info.texels.as_slice();
            let surface = WaterSurface {
                vertices: &vertices,
                indices: &indices,
                bounds: (
                    Vec3::from(mesh.bounds_min.each_ref().map(|value| value.to_native())),
                    Vec3::from(mesh.bounds_max.each_ref().map(|value| value.to_native())),
                ),
                info: WaterInfo {
                    origin: info.origin.each_ref().map(|value| value.to_native()),
                    texel: info.texel.to_native(),
                    width: info.width.to_native(),
                    height: info.height.to_native(),
                    texels,
                    flow_scale: info.flow_scale.to_native(),
                },
            };
            // Stage it hidden even for a visible replacement. At the draw limit the old mesh must
            // keep its place until the new upload succeeds.
            let (look, order) = self.water_look(id);
            let handle = renderer.upload_water(surface, WaterLook { shown: false, ..look })?;
            if let Some(previous) = self.water.insert(id, Held { slot, generation, object: handle }) {
                if look.shown
                    && let std::collections::hash_map::Entry::Vacant(slot) = self.previous_water.entry(id)
                {
                    slot.insert(previous.object);
                } else {
                    renderer.free_water(previous.object);
                }
            } else if look.shown {
                renderer.set_ordered_water_look(handle, look, order);
            }
        } else if let Some(probes) = upload.get::<ReflectionProbes>() {
            // Every set goes on the renderer as it comes, which keeps their texels; the one wanted is shown by
            // `follow_wanted_reflections`. A new version (hot reload) replaces the old, which is hidden as it goes.
            if self
                .reflections
                .get(&id)
                .is_some_and(|held| held.slot == slot && held.generation >= generation)
            {
                return Ok(());
            }
            let handle = renderer.upload_reflection_probes(probes)?;
            let object = (handle, probes.key_hours().collect());
            if let Some(previous) = self.reflections.insert(id, Held { slot, generation, object }) {
                renderer.free_reflection_probes(previous.object.0);
                if self.shown_reflections == Some(id) {
                    self.shown_reflections = None;
                }
            }
        }
        Ok(())
    }

    /// Shows the set of reflection probes the stage wants, once it's uploaded, or none for a zone without
    /// (M5 L3). A trip's arrival changes which it wants, and shows it under its wipe, made over frames (M6 E4); a
    /// set that can't be shown is logged and the zone reflects its sky.
    fn follow_wanted_reflections(&mut self, renderer: &mut Renderer) {
        self.follow_shown_reflections(renderer);
        // The cover's set is on, or nothing is wanted: anything shown after is whole at once.
        if self.shown_reflections == self.wanted_reflections {
            self.covered_show = false;
        }
        self.reflections_whole = renderer.reflection_probes_whole();
    }

    fn follow_shown_reflections(&mut self, renderer: &mut Renderer) {
        let wanted = self.wanted_reflections.filter(|id| self.reflections.contains_key(id));
        let wanted = wanted.filter(|_| !self.reflections_refused());
        if self.shown_reflections == wanted {
            return;
        }
        let handle = wanted.and_then(|id| self.reflections.get(&id)).map(|held| held.object.0);
        let shown = if self.covered_show {
            renderer.set_reflection_probes_covered(handle)
        } else {
            renderer.set_reflection_probes(handle)
        };
        match shown {
            Ok(()) => self.shown_reflections = wanted,
            Err(error) => {
                tracing::error!(target: LOG_TARGET, %error, "a zone's reflection probes didn't reach the renderer");
                if let Err(error) = renderer.set_reflection_probes(None) {
                    tracing::error!(target: LOG_TARGET, %error, "hiding a zone's reflection probes failed");
                }
                self.shown_reflections = None;
                self.covered_show = false;
                self.refused_reflections =
                    wanted.and_then(|id| self.reflections.get(&id)).map(|held| (held.slot, held.generation));
            }
        }
    }

    /// Wants set `id` shown from the next update, or none. A zone opened again tries a set the renderer refused again:
    /// it may only have been short of memory.
    fn want_reflections(&mut self, id: Option<AssetId>) {
        (self.wanted_reflections, self.refused_reflections) = (id, None);
    }

    /// Whether the renderer refused to show the version held of the set wanted.
    fn reflections_refused(&self) -> bool {
        let held = self.wanted_reflections.and_then(|id| self.reflections.get(&id));
        held.is_some_and(|held| self.refused_reflections == Some((held.slot, held.generation)))
    }

    /// Puts the grid the stage wants on `renderer` if another is there, from the bytes the server kept of it,
    /// `wanted`'s; or takes the last one off for a zone with none (M5 M6). A trip's arrival changes which it
    /// wants. One not yet uploaded goes on with its upload.
    fn follow_wanted_grid(
        &mut self,
        server: &AssetServer,
        wanted: Option<&Handle<ProbeGrid>>,
        renderer: &mut Renderer,
    ) {
        if self.probe_grid.as_ref().map(|(id, _)| *id) == self.wanted_grid {
            return;
        }
        let Some(id) = self.wanted_grid else {
            if let Err(error) = renderer.set_probe_grid(None) {
                tracing::error!(target: LOG_TARGET, %error, "taking a zone's probe grid off the renderer failed");
            }
            self.probe_grid = None;
            return;
        };
        let Some(&(slot, generation)) = self.grids.get(&id) else { return };
        if self.refused_grid == Some((slot, generation)) {
            return;
        }
        let Some(grid) = wanted.filter(|handle| handle.id() == id).and_then(|handle| server.get(handle))
        else {
            return;
        };
        match renderer.set_probe_grid(Some(grid)) {
            Ok(()) => {
                self.probe_grid = Some((id, Held { slot, generation, object: grid.key_hours().collect() }));
            }
            Err(error) => {
                // The renderer took its last grid off: the zone stays lit by its hemisphere.
                tracing::error!(target: LOG_TARGET, %error, grid = %id, "a zone's probe grid didn't reach the renderer");
                self.probe_grid = None;
                self.refused_grid = Some((slot, generation));
            }
        }
    }

    /// Marks the textures of `meshes`' materials, and of the parts a look among them attaches, held whole for this
    /// frame's [`Self::follow_levels`].
    fn hold_whole(&mut self, meshes: &[MeshHandle]) {
        self.levels.clear_whole_now();
        // A look's parts are held whole with it (M6 W19b), as what it draws.
        let parts = |mesh| self.variant_parts.get(mesh).into_iter().flatten().map(|part| &part.mesh);
        for mesh in meshes.iter().flat_map(|mesh| std::iter::once(mesh).chain(parts(mesh))) {
            for material in MeshMaterials::visible(*mesh, &self.mesh_materials) {
                for &(texture, _) in self.material_textures.get(&material).into_iter().flatten() {
                    self.levels.hold_whole_now(texture);
                }
            }
        }
    }

    /// Raises and lowers textures toward what's wanted of them ([`TextureLevels::follow`]).
    fn follow_levels(&mut self, server: &mut AssetServer, renderer: &mut Renderer, unlimited: bool) {
        // Under a trip's wipe, the first view's levels come at the wipe's budget (M5 Z2).
        self.levels.set_arriving(!matches!(self.give_back, GiveBack::Idle));
        let change = self.levels.follow(&mut self.textures, server, renderer, unlimited);
        self.texture_bytes = self.texture_bytes.saturating_add_signed(change);
    }

    /// Gives an unloaded asset's GPU objects back. A texture's is let go of here, and goes when the last
    /// material bound to it has (its `wgpu::Texture` is shared with their bind groups). A mesh or
    /// material goes to the next [`Self::free_stale`], and from there when nothing draws it and no frame
    /// can be reading it, which the renderer sees to.
    fn unload(&mut self, unloaded: Unloaded) {
        let Unloaded { id, kind, slot } = unloaded;
        if self.textures.get(&id).is_some_and(|held| held.slot == slot)
            && let Some(held) = self.textures.remove(&id)
        {
            self.texture_bytes -= held.object.bytes();
            self.levels.tail_unloaded(id);
        }
        if kind == AssetKind::TextureLevel {
            self.levels.level_unloaded(slot);
        }
        if self.materials.get(&id).is_some_and(|held| held.slot == slot)
            && let Some(held) = self.materials.remove(&id)
        {
            self.stale_materials.push(held.object);
            for (texture, whole) in self.material_textures.remove(&id).into_iter().flatten() {
                self.levels.unbind(texture, whole);
            }
        }
        if self.meshes.get(&id).is_some_and(|held| held.slot == slot)
            && let Some(held) = self.meshes.remove(&id)
        {
            self.stale_meshes.push(held.object.handle);
            self.mesh_materials.remove(&held.object.handle);
            if let Some((_, copy)) = self.kept_meshes.iter_mut().find(|(kept, _)| *kept == id) {
                *copy = None;
            }
        }
        if self.variants.get(&id).is_some_and(|held| held.slot == slot)
            && let Some(held) = self.variants.remove(&id)
        {
            self.stale_meshes.push(held.object);
            self.mesh_materials.remove(&held.object);
            self.variant_parts.remove(&held.object);
        }
        // The renderer keeps the grid it holds, its own copy, until `follow_wanted_grid` takes it off or puts
        // another on: a trip's arrival unmounts the last zone's pack, and so its grid, before the next update
        // takes that grid off (M5 M6).
        self.grids.retain(|_, (held, _)| *held != slot);
        if self.reflections.get(&id).is_some_and(|held| held.slot == slot)
            && let Some(held) = self.reflections.remove(&id)
        {
            self.stale_reflections.push(held.object.0);
            if self.shown_reflections == Some(id) {
                self.shown_reflections = None;
            }
        }
        if self.water.get(&id).is_some_and(|held| held.slot == slot)
            && let Some(held) = self.water.remove(&id)
        {
            self.stale_water.push(held.object);
        }
        if self.coasts.get(&id).is_some_and(|held| held.slot == slot) {
            self.coasts.remove(&id);
            self.water_changed = true;
        }
    }
}

/// What sees each upload as the renderer takes it, and makes copies of its own on that renderer: a game's
/// recolors of its character. Given to [`crate::StageDesc`], or to [`Content::watch_uploads`] before the character
/// loads. It's `Send`, as the rest of a [`Content`] is (held below at compile time), so a content can be made off
/// the frame and handed to one (the editor's thumbnails' stage, M6 T10).
pub trait UploadWatcher: std::any::Any + Send {
    /// Prepares material copies without changing published handles or generations. The caller
    /// adopts the returned `(existing, prepared)` pairs together with the primary material.
    fn prepare_material<'t>(
        &mut self,
        id: AssetId,
        generation: u32,
        material: &ArchivedMaterial,
        textures: &dyn Fn(AssetId) -> Option<&'t GpuTexture>,
        renderer: &mut Renderer,
    ) -> Result<Vec<(MaterialHandle, MaterialHandle)>, UploadError>;

    /// Publishes prepared material handles and generations after successful adoption.
    fn commit_material(&mut self);

    /// Gives back all temporary material copies after a refused preparation.
    fn discard_material(&mut self, renderer: &mut Renderer);

    /// Prepares copies of a character without changing any published mesh or generation.
    /// Return `(existing, prepared)` pairs for copies that retain an existing handle; newly
    /// uploaded copies stay private until `commit_character`. Every fallible operation belongs
    /// here. The caller discards all preparations on failure or adopts every pair together.
    fn prepare_character(
        &mut self,
        generation: u32,
        mesh: &ArchivedMesh,
        materials: &dyn Fn(AssetId) -> Option<MaterialHandle>,
        renderer: &mut Renderer,
    ) -> Result<Vec<(MeshHandle, MeshHandle)>, UploadError>;

    /// Publishes the prepared handles and generations after all renderer adoptions succeeded.
    /// This must not allocate GPU resources or perform fallible work.
    fn commit_character(&mut self);

    /// Gives back all temporary character meshes without changing the published copies.
    /// Called even if preparation failed partway through.
    fn discard_character(&mut self, renderer: &mut Renderer);

    /// One with nothing made yet, for a new renderer.
    fn for_new_renderer(&self) -> Box<dyn UploadWatcher>;
}

// A content is made on the warm-up pool and handed to a frame (M6 T10): a field that isn't `Send` fails here, in
// this crate, not in the editor that relies on it.
const _: fn() = || {
    fn send<T: Send>() {}
    send::<Content>();
};

/// What one renderer holds of loaded assets, set aside while a new renderer is tried
/// ([`Content::renderer_rebuilt`]).
pub struct RendererAssets(GpuAssets);

/// `named`, and those of `held` that `in_use` lists: a graph still playing reads them until its next
/// state's start, one waiting reads them from then, and each draws the rest pose without them
/// ([`sapphire_anim::GraphPlayer::clips_in_use`]). The rest go, so what's held is at most
/// [`crate::anim_graph::MAX_HELD_CLIPS`], however many edits come before a state starts.
fn keeping_held(
    mut named: Vec<(AssetId, Handle<Clip>)>,
    held: &[(AssetId, Handle<Clip>)],
    in_use: &[AssetId],
) -> Vec<(AssetId, Handle<Clip>)> {
    for old in held {
        if in_use.contains(&old.0) && !named.iter().any(|(id, _)| *id == old.0) {
            named.push(old.clone());
        }
    }
    named
}

/// Exact identity of one visible source: generation zero can be either pending or resident.
type SourceStamp = (AssetId, u32, bool);

/// A graph owner's last exposed source view. The fixed snapshot follows exactly the bounded
/// prefix ClipTable exposes, retaining duplicate order and first-match lookup semantics.
pub(crate) struct SourceRevision {
    graph: Option<SourceStamp>,
    clips: Box<[Option<SourceStamp>; MAX_HELD_CLIPS]>,
    len: usize,
    revision: u64,
}

impl SourceRevision {
    pub(crate) fn new() -> Self {
        Self { graph: None, clips: Box::new([None; MAX_HELD_CLIPS]), len: 0, revision: 0 }
    }

    fn held(
        &mut self,
        server: &AssetServer,
        clock: &Cell<u64>,
        graph: &Handle<GraphProgram>,
        clips: &[(AssetId, Handle<Clip>)],
    ) -> u64 {
        let graph = (graph.id(), server.generation(graph), server.get(graph).is_some());
        let clips = clips.iter().map(|(id, clip)| (*id, server.generation(clip), server.get(clip).is_some()));
        self.observe(graph, clips, clock)
    }

    fn observe(
        &mut self,
        graph: SourceStamp,
        clips: impl ExactSizeIterator<Item = SourceStamp> + Clone,
        clock: &Cell<u64>,
    ) -> u64 {
        let clips = clips.take(MAX_HELD_CLIPS);
        let len = clips.len();
        if self.graph == Some(graph)
            && self.len == len
            && self.clips[..len].iter().copied().eq(clips.clone().map(Some))
        {
            return self.revision;
        }
        // Revisions never alias an earlier exposed view, even if an owner is replaced. Exhaustion
        // is a fatal invariant failure before publishing a changed snapshot or reusing an ID.
        let revision = clock.get().checked_add(1).expect("Content source revisions exhausted");
        clock.set(revision);
        self.graph = Some(graph);
        for (slot, stamp) in self.clips.iter_mut().zip(clips) {
            *slot = Some(stamp);
        }
        if len < self.len {
            self.clips[len..self.len].fill(None);
        }
        self.len = len;
        self.revision = revision;
        revision
    }
}

/// A graph's program and the clips it names, kept resident.
struct HeldGraph {
    graph: Handle<GraphProgram>,
    clips: Vec<(AssetId, Handle<Clip>)>,
    source_revision: RefCell<SourceRevision>,
    acknowledged: u64,
    /// What it binds against, for anyone but a playable kind, which has a rig and a mesh besides
    /// ([`GraphKey::playable`]).
    #[cfg_attr(not(feature = "dev"), allow(dead_code))]
    skeleton: Option<Handle<Skeleton>>,
    /// The graph live tuning took, compiled as the cook compiles it, over the cooked one until a cook
    /// lands ([`newest_saved`]).
    #[cfg(feature = "dev")]
    live: Option<GraphProgram>,
    /// The last cooked generation reconciled with the owner's source files.
    #[cfg(feature = "dev")]
    cooked: u32,
    /// Only the most recent generation can deliver a result.
    #[cfg(feature = "dev")]
    pending: Option<PendingGraph>,
}

impl HeldGraph {
    /// Takes handles on the clips it names now, [keeping](keeping_held) those of its own that are `in_use`.
    fn hold_clips(&mut self, server: &mut AssetServer, in_use: &[AssetId]) -> Result<(), LoadError> {
        #[cfg(feature = "dev")]
        if self.pending.is_some() {
            return Ok(());
        }
        let Some(ids) = self.clip_ids(server) else { return Ok(()) };
        let clips = ids.into_iter().map(|id| Ok((id, server.load_with(id, LoadPriority::Critical)?)));
        self.clips = keeping_held(clips.collect::<Result<_, LoadError>>()?, &self.clips, in_use);
        Ok(())
    }

    /// The clips it names now, once it's resident.
    fn clip_ids(&self, server: &AssetServer) -> Option<Vec<AssetId>> {
        #[cfg(feature = "dev")]
        if let Some(live) = &self.live {
            return Some(live.clips.iter().map(|clip| clip.id).collect());
        }
        Some(server.get(&self.graph)?.clip_ids().collect())
    }

    /// The program a character binds: the one live tuning took, or the cooked one.
    fn program(&self, server: &AssetServer) -> Result<GraphProgram, String> {
        // A simultaneous skeleton change or another owner's edit may try to bind this owner
        // before its save has been checked. Leave the current driver playing until then.
        #[cfg(feature = "dev")]
        if self.pending.is_some() {
            return Err("its saved graph is still loading".into());
        }
        #[cfg(feature = "dev")]
        if let Some(live) = &self.live {
            return Ok(live.clone());
        }
        let graph = server.get(&self.graph).ok_or("its cooked graph isn't resident")?;
        graph.to_program().map_err(|error| error.to_string())
    }

    /// Its clips, as a frame's evaluation reads them. Allocates nothing. The revision refresh
    /// stays at this exposure boundary: blocking loaders can advance the server outside update.
    fn table<'a>(&self, server: &'a AssetServer, clock: &Cell<u64>) -> ClipTable<'a> {
        let revision = self.version(server, clock);
        ClipTable::new(revision, self.clips.iter().map(|(id, clip)| (*id, server.get(clip))))
    }

    fn version(&self, server: &AssetServer, clock: &Cell<u64>) -> u64 {
        self.source_revision.borrow_mut().held(server, clock, &self.graph, &self.clips)
    }
}

/// What a weather laid over every zone's from a load on (a tool's, or what photo mode may lay wherever it opens)
/// brings to what the zones draw through (M6 Z1c, [`Content::expect_weather`]): a storm deck, whose shadow every
/// receiver takes as a constant, and a cover, whose terrain is a set of its own; and wet surfaces, whose twins, like
/// the cover's, are built with the packs' meshes rather than in a warm-up of their own after them (M6 Z1d). What
/// else it brings adds a pipeline or two and changes none, so the scene's own declaration builds it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LaidWeather {
    pub storms: bool,
    pub covers: bool,
    pub wet: bool,
}

impl LaidWeather {
    /// What `weather`, holding a tool's plan or state as the scene will, and the surfaces' `shares` where the tool
    /// sets them, bring.
    #[must_use]
    pub fn of(weather: &WeatherSystem, shares: Option<Weather>) -> Self {
        Self {
            storms: weather.may_storm(),
            covers: weather.may_cover()
                || shares.is_some_and(|shares| shares.is_covered() || shares.ice > 0.0),
            // As the scene declares its wet surfaces ([`crate::scene::Scene::may_be_wet`]): by the shares where the
            // tool sets them, else by what the weather may show.
            wet: shares.map_or_else(|| weather.may_be_wet(), |shares| shares.is_wet()),
        }
    }
}

/// A zone's look asked for a part before it's lit ([`Content::ask_for_zone_look`]): its handles, which keep it
/// loading. [`Content::begin_zone`] asks for the same and takes on what has come.
struct AskedLook {
    probes: Option<Handle<ProbeGrid>>,
    sky: Option<Handle<Material>>,
    reflections: Option<Handle<ReflectionProbes>>,
}

/// The asset server, what it has uploaded, and the character it keeps loaded.
///
/// Graph source revisions belong to this Content lifetime. Replacing the whole asset owner
/// requires rebinding its scene assets and animation drivers; a newly bound driver can use
/// `continue_from` to keep playback while resetting its cached source view. Renderer rebuilds
/// keep this owner and its source revision clock.
pub struct Content {
    // Drop order: the uploaded GPU objects, then the server, whose IO thread joins last.
    gpu: GpuAssets,
    /// What a character built from here moves by ([`Self::set_character_motion`]).
    character_motion: sapphire_anim::CharacterMotion,
    /// How its IK places its feet and turns its head ([`Self::set_body_tuning`]).
    body_tuning: sapphire_anim::BodyTuning,
    /// The character's mesh's ID: the mannequin's unless the scene asked for another.
    character_id: AssetId,
    /// What the scene asked for as its character: [`Self::character_id`], or the playable kind whose mesh it
    /// is (M5 C8).
    character_asked: AssetId,
    character: Handle<Mesh>,
    /// The shader swatches' materials, once asked for (`--swatches`).
    #[cfg(feature = "samples")]
    swatches: Vec<Handle<Material>>,
    /// The material layer samples' materials, once asked for (`--materials`).
    #[cfg(feature = "samples")]
    layer_samples: Vec<Handle<Material>>,
    /// The face test head, once asked for (`--faces`).
    #[cfg(feature = "samples")]
    face_head: Option<Handle<Mesh>>,
    /// The courtyard, once asked for (`--environment`).
    #[cfg(feature = "samples")]
    courtyard: Option<Handle<Mesh>>,
    /// The fog cards, once asked for: the town's, and the courtyard's (`--environment` with fog).
    fog_cards: Vec<Handle<Mesh>>,
    /// The foliage samples, once asked for (`--foliage`).
    #[cfg(feature = "samples")]
    foliage: Vec<Handle<Mesh>>,
    /// The hard-edged outline sample, once asked for (`--hard-edges`).
    #[cfg(feature = "samples")]
    hard_edges: Option<Handle<Mesh>>,
    /// The arcade and the courtyard's probe grid, once asked for (`--probes`).
    #[cfg(feature = "samples")]
    probes: Option<(Handle<Mesh>, Handle<ProbeGrid>)>,
    /// The look-dev town's plants and mountains, once asked for (`--look-dev`). Its cells are the zone's.
    town: Vec<Handle<Mesh>>,
    /// The entry an opening zone's inventory leaves out ([`Self::leave_out_of_zones`]).
    left_out_of_zones: Option<String>,
    /// The zone on stage's probe grid, which the renderer holds one of: the server keeps its bytes, which a
    /// tier's renderer takes again (M4 H4), and a trip's arrival puts on (M5 M6).
    zone_probes: Option<Handle<ProbeGrid>>,
    /// The zone on stage's sky material, if it names one (M5 M6).
    zone_sky: Option<Handle<Material>>,
    /// The zone on stage's reflection probes, if it has any (M5 L3), which the renderer holds once uploaded.
    zone_reflections: Option<Handle<ReflectionProbes>>,
    /// The zone on stage's terrain, if it has any (M6 W13a), which each update gives the renderer once it's in
    /// (the `terrain` module); with none, the renderer draws none.
    zone_terrain: Option<ZoneTerrain>,
    /// How a zone with terrain draws its ground (the sandbox's `--terrain`).
    ground: ZoneGround,
    /// The zone on stage's plants in the foliage field: its foliage's kinds and its placed cells (M6 G2b).
    zone_field: ZoneField,
    /// What [`Self::ask_for_zone_look`] asked for, held loading until [`Self::begin_zone`] takes it on.
    asked_look: Option<AskedLook>,
    /// What the zone on stage draws through ([`Self::zone_draws`]), or the one a load expects
    /// ([`Self::expect_zone`]).
    zone_drawn: Option<PipelineInventory>,
    /// What a tool's weather laid over the zones brings to the zone a load expects ([`Self::expect_weather`]).
    laid_weather: LaidWeather,
    /// The zone on stage's water: each body's drawn surface and the materials they name (M6 W3b), which the
    /// renderer holds once uploaded. Let go of with the zone.
    zone_water: Vec<Handle<WaterMesh>>,
    zone_water_materials: Vec<Handle<Material>>,
    /// The zone on stage's water bodies as the twin reads them (M6 H1a): each one's shape from the zone's own
    /// volumes, and the material its surface names, whether the water draws or not ([`twin_water`]).
    zone_twin: Vec<TwinWater>,
    water_source: Option<WaterSource>,
    /// The zone on stage, watched for a recook that names another look or ground ([`Self::follow_zone_names`]). None
    /// for a layout, which its editor lays again.
    zone_names: Option<ZoneNames>,
    /// The layers footsteps read, built again as the zone on stage's terrain has a later version, until the scene takes
    /// them ([`Self::take_ground_again`]).
    ground_again: Option<GroundBuild>,
    /// The meshes the zone places undrawn moved as its terrain gave way to another, or to none
    /// ([`Self::take_zone_stand_ins_moved`]).
    stand_ins_moved: bool,
    /// The water, terrain and foliage on stage are a layout's ([`Self::mount_zone_layout`], M6 H7, W14c), which the
    /// next layout lets go of ([`Self::leave_zone_layout`]).
    layout_zone: bool,
    /// The last whole layout's cells' plants (M6 W14c), held from one layout to the next, so a layout again of the
    /// same zone (the editor's pane, after every stroke) takes each set as loaded rather than decoding it again.
    layout_sets: Vec<Handle<ScatterSet>>,
    /// Counts the changes to the zone on stage's water as the twin reads it ([`Self::water_bodies`], M6 H1a).
    water_stamp: u64,
    /// Zones' reflection probes are asked for; off, none is loaded and the sky alone is reflected
    /// (`--no-reflection-probes`, which the scenes captured before them keep).
    reflection_probes: bool,
    /// Zones' water surfaces are loaded and drawn (M6 W3b); off, none is (`--water off`, a development build's
    /// arm for the water's timed probe).
    water: bool,
    /// How zones' seas draw (M6 H1b): through the grid, as a plane, or with `None` not at all (`--ocean`, a
    /// development build's arms for the grid's timed probe).
    sea_draw: Option<SeaDraw>,
    /// Zones' probe grids are asked for; off, none is loaded and the environment keeps the hemisphere
    /// (`--no-probe-grid`, M6 B4: what the benchmark's district drew before it had one).
    probe_grids: bool,
    /// The weather's rain and snow fall; off, no zone declares their pipeline, though its shelter still streams for
    /// the other readers (`--precipitation off`, M6 W6, with `Scene::set_precipitation`).
    precipitation: bool,
    /// How zones' streamers pace their frames, and with [`StreamPace::Steps`] every load in flight lands before an
    /// update: a counting walk's ([`Self::set_stream_pace`]).
    stream_pace: StreamPace,
    /// Zones' fog volumes are drawn (M6 V2); off, none is taken or declared (`--no-fog-volumes`, which the
    /// scenes captured in the nature zone before them keep).
    fog_volumes: bool,
    /// Zones' backdrops are placed (M6 W22); off, none is (`--far-land off`).
    far_land: bool,
    /// The weather's storm sky draws; off, no zone declares the sky's storm variants (`--storm-sky off`, M6 Y4,
    /// with `Scene::set_storm_sky`).
    storm_sky: bool,
    /// The sky's optics draw; off, no zone declares their variants (`--sky-optics off`, M6 V11, with
    /// `Scene::set_sky_optics`).
    sky_optics: bool,
    /// Zones' light beams are declared and drawn; off, none is (`--beams off`, M6 V10, with `Scene::set_beams`: a
    /// development build's arm for the beams' timed probe).
    beams: bool,
    /// Feet leave prints; off, no zone declares the footprints' pipeline or builds their atlas (`--footprints off`,
    /// M6 V7, with `Scene::set_footprints`).
    footprints: bool,
    /// A zone's plants shed leaves and petals; off, no zone declares the effect meshes for them
    /// (`--shedding off`, M6 N16, with `Scene::set_shedding`).
    shedding: bool,
    /// Froxel fog in every zone (`--froxels on`), in none (`off`) or as each zone says (`None`, M6 V14a, with
    /// `Scene::set_froxels`): what a zone declares their grid and pipelines by.
    froxels: Option<bool>,
    /// The meshes whose textures are held whole whatever the views read ([`Self::keep_textures_whole`]).
    whole_meshes: Vec<MeshHandle>,
    /// The streamer's pool a run set, over the tier's ([`Self::set_texture_pool`]).
    texture_pool: Option<u64>,
    /// The tier's budget, even while overridden, and the smaller one a ready renderer needs.
    tier_pool: u64,
    preparing_pool: Option<u64>,
    /// Bytes of levels a frame may write raising streamed textures: the tier's `texture_raise_kib`.
    texture_raise: u64,
    /// The pipelines of zones coming next and those a load left for after its screen, warming up off the
    /// frame: see [`Self::queue_zone_prewarm`] and [`Self::warm_after_load`].
    zone_prewarms: Vec<OffFrameWarm>,
    /// What asking for them took this frame: [`Self::zone_prewarm_time`].
    zone_prewarm_time: std::time::Duration,
    /// How far the renderer's warm-up had got at the last update: [`Self::warm_up`].
    warm_up: WarmUpProgress,
    /// The playable kinds loaded, each with its rig and skeleton ([`Self::load_playable`]).
    playables: Vec<HeldPlayable>,
    /// The kind the character draws as, once one is ([`Self::draw_character_as`]).
    character_kind: Option<AssetId>,
    /// The character has come to draw as another kind since [`Self::take_character_changed`] last said.
    character_switched: bool,
    /// The clip the character plays, once asked for (`--clip`), and the version the scene last
    /// knew of ([`Self::take_clip_changed`]).
    clip: Option<Handle<Clip>>,
    clip_version: u32,
    /// The graphs loaded, by whose they are: the character's once asked for (`--graph`, `--arena`), and
    /// whatever a game named. And the versions the scene last knew of ([`Self::take_graph_changed`]).
    graphs: Vec<(GraphKey, HeldGraph)>,
    /// Shared issuer for every held owner, including replacements under the same GraphKey.
    source_revision_clock: Cell<u64>,
    /// The sky material the scene draws: [`SKY`] unless the scene wants another.
    sky_id: AssetId,
    /// The sky material, once asked for.
    sky: Option<Handle<Material>>,
    /// The voice language chosen beside the base (M6 U13b), whose pack a read of voice lines mounts if the install
    /// holds it: empty, and the base's alone.
    voice_language: String,
    /// The IO thread the server's packs are read on, to follow content a download placed files over
    /// ([`Self::follow_content`]): none over a server of a test's.
    io: Option<Arc<IoThread>>,
    server: AssetServer,
    /// What the server reads through in `dev` builds: packs pushed over live link, over the
    /// platform's.
    #[cfg(feature = "dev")]
    live_packs: Arc<LivePacks>,
    /// The files hot reload reads each fighter's graph from, on a machine that has them.
    #[cfg(feature = "dev")]
    graph_files: Vec<(GraphKey, PathBuf)>,
    #[cfg(feature = "dev")]
    stock_inputs_locked: bool,
}

/// Whose graph it is: a playable kind's, by the kind (M5 C7), or another's by a name its owner gives (M2 T2),
/// and a number for an owner with several, as a fight has a graph for each kind of enemy (M3 B3b). Each binds
/// against its own skeleton.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GraphKey(GraphOwner);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GraphOwner {
    Named { name: &'static str, number: u16 },
    Playable(AssetId),
}

impl GraphKey {
    /// The graph named `name`, its owner's first.
    #[must_use]
    pub const fn new(name: &'static str) -> Self {
        Self(GraphOwner::Named { name, number: 0 })
    }

    /// The graph of the playable kind `kind`, which [`Content::load_graph`] loads and binds against the
    /// kind's rig and skeleton ([`Content::load_playable`]).
    #[must_use]
    pub const fn playable(kind: AssetId) -> Self {
        Self(GraphOwner::Playable(kind))
    }

    /// Its owner's graph number `number`, 0 being this one. A playable kind's graph is its alone, and takes
    /// no number.
    #[must_use]
    pub const fn numbered(self, number: u16) -> Self {
        match self.0 {
            GraphOwner::Named { name, .. } => Self(GraphOwner::Named { name, number }),
            GraphOwner::Playable(_) => self,
        }
    }

    /// The playable kind whose graph it is, if it's one's.
    #[must_use]
    pub const fn kind(self) -> Option<AssetId> {
        match self.0 {
            GraphOwner::Playable(kind) => Some(kind),
            GraphOwner::Named { .. } => None,
        }
    }
}

impl std::fmt::Display for GraphKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            GraphOwner::Named { name, number: 0 } => formatter.write_str(name),
            GraphOwner::Named { name, number } => write!(formatter, "{name} {number}"),
            GraphOwner::Playable(kind) => write!(formatter, "playable kind {kind}"),
        }
    }
}

/// How long reading a playable kind's cooked document may wait for its pack: it's a few hundred bytes.
const PLAYABLE_READ: std::time::Duration = std::time::Duration::from_secs(15);

/// Holds each part the look `variant` attaches to a joint of a skeleton of `joints` joints (M6 W19b), naming the
/// part and its joint where one isn't.
fn parts_on_joints(variant: &ArchivedVariant, joints: usize) -> Result<(), String> {
    for (index, part) in variant.attached.iter().enumerate() {
        let joint = part.joint.to_native();
        if usize::from(joint) >= joints {
            return Err(format!(
                "its part `attached[{index}]` (mesh {}) is on joint {joint}, which the kind's skeleton of {joints} \
                 joints lacks",
                part.mesh
            ));
        }
    }
    Ok(())
}

/// The look of the playable kind `kind`, from its cooked document (M5 C8), loading it until it's read.
fn read_playable(server: &mut AssetServer, kind: AssetId) -> Result<PlayableLook, String> {
    let stopwatch = Stopwatch::start();
    let remaining = || PLAYABLE_READ.saturating_sub(stopwatch.elapsed());
    let handle =
        server.load_with::<Playable>(kind, LoadPriority::Critical).map_err(|error| error.to_string())?;
    let cooked = server.finish_cpu(&handle, &remaining).map_err(|error| error.to_string())?;
    PlayableLook::of(kind, &cooked.view().to_playable())
}

/// The mesh the scene's character is when it's `character`: itself, or a playable kind's mesh (M5 C8).
fn character_mesh(server: &mut AssetServer, character: AssetId) -> Result<AssetId, String> {
    if server.kind_of(character) == Some(AssetKind::Playable) {
        Ok(read_playable(server, character)?.mesh)
    } else {
        Ok(character)
    }
}

/// A playable kind [`Content::load_playable`] loaded: its look, its own mesh if it isn't the character's, its
/// rig, skeleton and the skeleton's ragdoll profile, and the versions of its mesh, rig and skeleton the scene
/// last knew of
/// ([`Content::take_character_changed`]).
struct HeldPlayable {
    look: PlayableLook,
    /// Its mesh, when it draws with one of its own (M5 C8): the content keeps a copy, as it does a kind of
    /// enemy's ([`Content::keep_mesh_copy`]). None when it draws with the character's.
    mesh: Option<Handle<Mesh>>,
    rig: Handle<CharacterRig>,
    /// The skeleton its kept mesh's skin names, if it has one.
    skeleton: Option<Handle<Skeleton>>,
    /// That skeleton's cooked ragdoll profile (M6 A13), if the cook made one: what its drops read.
    ragdoll: Option<Handle<CookedRagdoll>>,
    /// Its mesh's cooked body (M7 I2), if the cook made one: what holds its drops' joints.
    body: MeshBody,
    versions: (u32, u32, u32),
    /// Its springs' clearance fit, kept while the character draws as another kind ([`Content::keep_fit`]).
    fit: Option<KeptFit>,
    /// Its own character motion, if its document names one (M5 C4).
    motion: Option<HeldMotion>,
    /// The look it wears (M6 W19), if not its own: the variant's ID and what holds it, its materials and their
    /// textures resident ([`Content::wear`]).
    worn: Option<(AssetId, Handle<Variant>)>,
}

/// A playable kind's own character motion (M5 C4): the cooked document, what it last read as, and the version
/// that was ([`Content::take_motions_changed`]).
struct HeldMotion {
    handle: Handle<Motion>,
    motion: sapphire_anim::CharacterMotion,
    version: u32,
}

/// A playable kind's hair and shirt clearance fit (M4 H4), kept while another kind draws (M5 C8): the fit, or
/// `None` for a kind it doesn't fit, and the versions of the mesh, rig and skeleton it was fitted to.
struct KeptFit {
    fit: Option<HeroineClearance>,
    versions: (u32, u32, u32),
}

#[cfg(feature = "dev")]
struct PendingGraph {
    generation: u32,
    result: mpsc::Receiver<Option<GraphProgram>>,
}

#[cfg(feature = "dev")]
impl HeldGraph {
    /// Replacing a receiver invalidates an older worker even if it finishes last. A cook
    /// without a local document needs no worker and binds on its usual frame.
    fn refresh(&mut self, owner: GraphKey, files: &[(GraphKey, PathBuf)], server: &AssetServer) -> bool {
        let generation = server.generation(&self.graph);
        if generation == self.cooked {
            return false;
        }
        if self.pending.as_ref().is_none_or(|job| job.generation != generation) {
            let paths: Vec<_> =
                files.iter().filter(|(key, _)| *key == owner).map(|(_, path)| path.clone()).collect();
            self.pending = if paths.is_empty() {
                None
            } else {
                let (send, result) = mpsc::sync_channel(1);
                sapphire_jobs::spawn_async(move || {
                    let _ = send.send(newest_saved(&paths));
                });
                Some(PendingGraph { generation, result })
            };
        }
        let saved = match &self.pending {
            None => None,
            Some(job) => match job.result.try_recv() {
                Ok(saved) => saved,
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(mpsc::TryRecvError::Disconnected) => {
                    tracing::warn!(target: LOG_TARGET, ?owner, "graph source job failed, using the cook");
                    None
                }
            },
        };
        self.pending = None;
        self.cooked = generation;
        self.live = saved.filter(|program| program.clips.iter().all(|clip| server.contains(clip.id)));
        if self.live.is_some() {
            tracing::info!(target: LOG_TARGET, ?owner, "a cook landed: the graph is what its file says");
        }
        true
    }
}

/// What the newest of the owner's `files` says its graph is, if there's one and it reads and compiles as the
/// cook compiles it ([`Target::COOKED`](sapphire_anim::Target::COOKED)): what binds, once a
/// cook has landed. A cook reads a document when it starts, so one that started before the newest save
/// brings what the file said then, and taking it for the newer because it arrived later would undo the save
/// with nothing to say so, while the file went on saying otherwise. So where there's a file it's the word,
/// and what a cook read is the same text. With no file, on a phone, or one that doesn't read yet or names a
/// clip no pack holds, which live tuning refuses too and can't bind, the cook is all there is. Moves do the
/// same (`LiveTuning::newest_of`).
#[cfg(feature = "dev")]
fn newest_saved(files: &[PathBuf]) -> Option<GraphProgram> {
    let mut graph = sapphire_anim::AnimGraph::from_document(&newest_text(files.iter())?).ok()?;
    graph.resolve(sapphire_assets::graph::clip_id);
    graph.compile_for(sapphire_anim::Target::COOKED).ok()
}

/// What [`Content::take_cook`] did with a new cook.
#[cfg(feature = "tools")]
#[derive(Debug, Default)]
pub struct CookTaken {
    /// The packs read again, and what each found.
    pub remounted: Vec<(String, RemountReport)>,
    /// The packs that didn't take the cook, and why: each keeps what it had.
    pub refused: Vec<(String, MountError)>,
}

/// The simulation digest omits presentation, so even a full digest match cannot choose
/// between two different lines or camera tracks. Only legacy slots need the pack scan.
fn resolve_presentations<T>(
    what: &str,
    requests: &[(Option<AssetId>, u64)],
    candidates: &[AssetId],
    mut load: impl FnMut(AssetId) -> Result<(Arc<T>, u64), AppInitError>,
) -> Result<Vec<Arc<T>>, AppInitError> {
    let mut legacy = Vec::new();
    for &id in candidates {
        let (asset, digest) = load(id)?;
        legacy.push((id, asset, digest));
    }
    requests.iter().map(|&(id, expected)| {
        if let Some(id) = id {
            let (asset, actual) = load(id)?;
            if actual != expected {
                return Err(AppInitError::msg(format!(
                    "{what} {id} has digest {actual:#018x}, expected {expected:#018x}. Run `cargo xtask content`"
                )));
            }
            return Ok(asset);
        }
        let mut found = legacy.iter().filter(|(_, _, digest)| *digest == expected);
        let Some((first, asset, _)) = found.next() else {
            return Err(AppInitError::msg(format!(
                "no cooked {what} has the simulation's {what} {expected:#018x}: run `cargo xtask content`"
            )));
        };
        if let Some((other, _, _)) = found.find(|(id, _, _)| id != first) {
            return Err(AppInitError::msg(format!(
                "ambiguous {what} {expected:#018x} matches {first} and {other}. Specify its asset ID"
            )));
        }
        Ok(Arc::clone(asset))
    }).collect()
}

impl Content {
    pub(crate) fn selection(&self) -> (AssetId, AssetId) {
        (self.character_asked, self.sky_id)
    }

    /// What the mounted packs' meshes draw through, and the skinning that deforms theirs (M3 K1), and everything the
    /// zone on stage, or the one a load expects ([`Self::expect_zone`]), draws through and with (M6 Z1c), a layout's
    /// water, ice and terrain among it: for a renderer to prewarm before any of them is uploaded.
    pub fn pipeline_inventory(&self) -> PipelineInventory {
        let frozen =
            |body: &Handle<WaterMesh>| self.gpu.water_looks.get(&body.id()).is_some_and(|look| look.frozen);
        let mut inventory = PipelineInventory {
            meshes: self.server.pipeline_keys(),
            skinning: true,
            probe_grid: self.zone_probes.is_some(),
            reflection_probes: self.zone_reflections.is_some(),
            water: self.zone_water.iter().any(|body| !frozen(body))
                || matches!(self.gpu.zone_sea, Some((_, SeaDraw::Plane))),
            ocean: matches!(self.gpu.zone_sea, Some((_, SeaDraw::Grid))),
            ice: self.zone_water.iter().any(frozen),
            terrain: self.zone_terrain.is_some(),
            foliage_field: self.zone_field.foliage().is_some(),
            // Its foliage reads grass's interaction buffer (M6 W15b), declared with its plants: the field's grass
            // and an entity's clumps and bushes alike, before its grass rules can be read. The renderer keeps the
            // read once declared, so kinds without grass never turn it off within the load.
            grass_trail: self.zone_field.foliage().is_some(),
            ..PipelineInventory::default()
        };
        if let Some(zone) = &self.zone_drawn {
            inventory.add(zone);
        }
        inventory
    }

    /// Leaves `entry` of [`PipelineInventory::entries`] out of what a zone builds as it opens, as a load's
    /// `--inventory-without` leaves it out of the packs': what proves a miss fails, whichever pack lists it.
    pub fn leave_out_of_zones(&mut self, entry: Option<String>) {
        self.left_out_of_zones = entry;
    }

    /// Asks for no zone's reflection probes from here on (`--no-reflection-probes`, M5 L3): zones reflect
    /// their sky alone, as before probes, and nothing of theirs is loaded, built or composed.
    pub fn without_reflection_probes(&mut self) {
        self.reflection_probes = false;
    }

    /// Loads and draws no zone's water surface from the next zone on (M6 W3b): the water probe's `off` arm.
    pub fn without_water(&mut self) {
        self.water = false;
    }

    /// How zones' seas draw from the next zone on (M6 H1b): through the grid (the default), as one flat plane of
    /// two triangles through the cooked bodies' pipelines, or, with `None`, not at all. The grid's timed probe's
    /// arms (`--ocean grid|plane|off`).
    pub fn set_sea_draw(&mut self, draw: Option<SeaDraw>) {
        self.sea_draw = draw;
    }

    /// How zones' seas draw ([`Self::set_sea_draw`]).
    pub(crate) fn sea_draw(&self) -> Option<SeaDraw> {
        self.sea_draw
    }

    /// The zone `zone`'s sea as this content draws it, if it has one and draws it.
    pub(crate) fn sea_to_draw(&self, zone: &ArchivedZone) -> Option<(ZoneSea, SeaDraw)> {
        zone_sea(zone).filter(|_| self.water).zip(self.sea_draw)
    }

    /// Whether zones' water surfaces are loaded and drawn ([`Self::without_water`]).
    pub(crate) fn draws_water(&self) -> bool {
        self.water
    }

    /// Draws a zone's ground as `ground` says from the next zone opened on (M6 W13a, the sandbox's `--terrain`):
    /// as its terrain, the meshes its tiles name as their stand-ins placed undrawn ([`ZoneGround::Terrain`]), or as
    /// those meshes, with no terrain asked for or put on the renderer ([`ZoneGround::Meshes`]).
    pub fn set_zone_ground(&mut self, ground: ZoneGround) {
        self.ground = ground;
    }

    /// How a zone with terrain draws its ground ([`Self::set_zone_ground`]).
    #[must_use]
    pub fn zone_ground(&self) -> ZoneGround {
        self.ground
    }

    /// Whether the renderer draws a zone's ground as terrain ([`ZoneGround::Terrain`]) for a zone that has one.
    pub(crate) fn draws_terrain(&self, presentation: &ArchivedZonePresentation) -> bool {
        self.ground == ZoneGround::Terrain && presentation.terrain.is_some()
    }

    /// Counts the changes to what [`Self::water_bodies`] reads: a zone's water coming or going, and a surface or a
    /// water material uploaded (a hot reload's too), as of the last [`Self::update`].
    #[must_use]
    pub fn water_stamp(&self) -> u64 {
        self.water_stamp
    }

    /// Whether the zone on stage holds any water body (M6 W5): what a stage declares a swimmer's splashes for.
    #[must_use]
    pub(crate) fn holds_zone_water(&self) -> bool {
        !self.zone_twin.is_empty()
    }

    /// The zone on stage's water bodies as the wave twin reads them (M6 H1a): each one's shape from the zone's own
    /// volumes, W2's, and its material's storm waves, from the block the renderer uploads (`WaterParams::waves`);
    /// flat for a body whose material names none, isn't a water material or isn't loaded (`--water off` loads
    /// none), as the renderer then draws it; and the sea's coast once it's in (M6 H2).
    #[must_use]
    pub fn water_bodies(&self) -> Vec<TwinBody> {
        let params_of = |material: AssetId| {
            let handle = self.zone_water_materials.iter().find(|handle| handle.id() == material)?;
            let material =
                self.server.get(handle).filter(|material| material.family == MaterialFamily::Water)?;
            WaterParams::from_block(material.params())
        };
        self.zone_twin
            .iter()
            .map(|&TwinWater { ref shape, material, surface, frozen }| {
                let params = material.and_then(params_of);
                let storm = params.map(|params| params.waves).unwrap_or_default();
                // A body naming no material, or one not loaded, draws with the renderer's own (M6 W4).
                let under = params.as_ref().map_or_else(UnderLook::default, UnderLook::of);
                let coast = (matches!(shape, WaterShape::Ocean { .. }))
                    .then(|| surface.and_then(|id| self.gpu.coasts.get(&id)))
                    .flatten()
                    .map(|held| Arc::clone(&held.object));
                TwinBody { shape: shape.clone(), storm, coast, under, frozen }
            })
            .collect()
    }

    /// Whether zones' reflection probes are asked for ([`Self::without_reflection_probes`]).
    pub(crate) fn reflects_probes(&self) -> bool {
        self.reflection_probes
    }

    /// Asks for no zone's probe grid from here on (`--no-probe-grid`, M6 B4): zones light their environment
    /// and characters by the hemisphere, as a zone without a grid does, and nothing of a grid is loaded or
    /// built. A renderer that had a grid before keeps it, as a zone without one leaves it.
    pub fn without_probe_grids(&mut self) {
        self.probe_grids = false;
    }

    /// Whether zones' probe grids are asked for ([`Self::without_probe_grids`]).
    pub(crate) fn uses_probe_grids(&self) -> bool {
        self.probe_grids
    }

    /// Draws no zone's fog volumes from the next zone's look on (`--no-fog-volumes`, M6 V2): its fog is the
    /// height fog's alone, as a zone without volumes draws, and no pipeline takes their constants for it.
    pub fn without_fog_volumes(&mut self) {
        self.fog_volumes = false;
    }

    /// Whether zones' fog volumes are drawn ([`Self::without_fog_volumes`]).
    pub(crate) fn draws_fog_volumes(&self) -> bool {
        self.fog_volumes
    }

    /// Lets no rain or snow fall from here on (`--precipitation off`, M6 W6, beside
    /// `Scene::set_precipitation`): no zone declares their pipeline. Its shelter still streams: the wet surfaces,
    /// the cover and the characters' weather read it (M6 Z3: off had taken the roofs too).
    pub fn without_precipitation(&mut self) {
        self.precipitation = false;
    }

    /// Paces the zones opened or coming from here on by `pace` (M6 fix): [`StreamPace::Clock`], the default, for
    /// the game, a bench and a timed run; [`StreamPace::Steps`] for a counting walk, whose count rows CI holds
    /// exactly on every machine, and a capture's sequence (M6 W25), whose every run draws the same pictures. At
    /// steps a zone's streamer stops a frame only at its entities, whatever the time
    /// (`sapphire_world::streaming`, "Paced by steps"), and each [`Self::update`] first waits, aside from play
    /// (exit test 2's count), for every read and decode in flight: so a mesh a frame's streaming asked for is
    /// uploaded at the next update and placed at the next streaming, however slow the machine's reads, while what a
    /// frame lands fits the tier's `upload_per_frame` (the walks upload a few KiB a frame). A trip's coming zone
    /// streams by steps too, but its look's parse isn't waited for: it lands when the parse finishes, so the
    /// frames around a trip aren't exact.
    pub fn set_stream_pace(&mut self, pace: StreamPace) {
        if pace != self.stream_pace {
            tracing::info!(target: LOG_TARGET, ?pace, "zones stream at this pace");
        }
        self.stream_pace = pace;
    }

    /// `settings` at the stage's pace ([`Self::set_stream_pace`]), its backdrop left out if
    /// [`Self::without_far_land`] said so: what every zone's streamer is made with.
    pub(crate) fn paced(&self, settings: StreamSettings) -> StreamSettings {
        StreamSettings {
            budget: StreamBudget { pace: self.stream_pace, ..settings.budget },
            backdrop: settings.backdrop && self.far_land,
            ..settings
        }
    }

    /// Places no zone's backdrop from here on (`--far-land off`, M6 W22): the nature zone's far ring and its
    /// outcrops, which stand in it, so a measure prices them against the land without them.
    pub fn without_far_land(&mut self) {
        self.far_land = false;
    }

    /// Draws no storm sky from here on (`--storm-sky off`, M6 Y4, beside `Scene::set_storm_sky`): no zone
    /// declares the sky's storm variants.
    pub fn without_storm_sky(&mut self) {
        self.storm_sky = false;
    }

    /// Draws no sky optics from here on (`--sky-optics off`, M6 V11, beside `Scene::set_sky_optics`): no zone
    /// declares their variants.
    pub fn without_sky_optics(&mut self) {
        self.sky_optics = false;
    }

    /// Draws no light beam from here on (`--beams off`, M6 V10, beside `Scene::set_beams`): no zone declares their
    /// pipeline.
    pub fn without_beams(&mut self) {
        self.beams = false;
    }

    /// The layers the open zone's terrain paints, built now (M6 V7: the zone walk's prints, on the kind each foot
    /// lands on): `None` for a zone naming no layer's kind, standing on no terrain, or whose build fails, which is
    /// warned of (its walk then prints on the terrain's one kind, if it names one).
    pub(crate) fn zone_ground_layers(&self) -> Option<sapphire_zone::GroundLayers> {
        match self.zone_terrain.as_ref()?.ground_layers_now(&self.server)? {
            Ok(layers) => Some(layers),
            Err(error) => {
                tracing::warn!(target: LOG_TARGET, %error, "the zone walk's prints read its terrain's one kind");
                None
            }
        }
    }

    /// Lays no footprints from here on (`--footprints off`, M6 V7, beside `Scene::set_footprints`): no zone
    /// declares their pipeline or builds their atlas, so the off arm is the build before them.
    pub fn without_footprints(&mut self) {
        self.footprints = false;
    }

    /// Sheds nothing from a zone's plants from here on (`--shedding off`, M6 N16, beside `Scene::set_shedding`): no
    /// zone declares the effect meshes for its leaves, so the off arm builds none it won't draw.
    pub fn without_shedding(&mut self) {
        self.shedding = false;
    }

    /// Lights froxel fog in every zone (`Some(true)`, `--froxels on`), in none (`Some(false)`) or as each zone's
    /// presentation says (`None`, the default), from here on (M6 V14a, beside `Scene::set_froxels`): what a zone
    /// declares their grid and pipelines by.
    pub fn set_froxels(&mut self, froxels: Option<bool>) {
        self.froxels = froxels;
    }

    /// Whether a zone whose presentation says `zone` lights froxel fog ([`Self::set_froxels`]).
    pub(crate) fn lights_froxels(&self, zone: bool) -> bool {
        self.froxels.unwrap_or(zone)
    }

    /// What a character built from here moves by: the shipped document, unless a game said otherwise. A
    /// playable kind whose document names a motion of its own moves by that instead
    /// ([`Self::character_motion_of`]).
    pub fn character_motion(&self) -> &sapphire_anim::CharacterMotion {
        &self.character_motion
    }

    /// What the playable kind `kind` moves by (M5 C4): its own character motion, once [`Self::load_playable`]
    /// has loaded it, or [`Self::character_motion`] for a kind that names none. Its cloth's chains are its
    /// rig's: loading it checked them.
    pub fn character_motion_of(&self, kind: AssetId) -> &sapphire_anim::CharacterMotion {
        self.held_playable(kind)
            .and_then(|held| held.motion.as_ref())
            .map_or(&self.character_motion, |held| &held.motion)
    }

    /// Whether any loaded playable kind's own character motion has a new version since the last call, read
    /// again: hot reload of a `.motion.ron` (M5 C4), which what stands takes up in place
    /// (`Scene::follow_content`). A new version that doesn't read, or names a chain the kind's rig lacks, is
    /// refused with a warning and the kind keeps what it had. Allocates nothing while nothing changed.
    pub(crate) fn take_motions_changed(&mut self) -> bool {
        let mut changed = false;
        for index in 0..self.playables.len() {
            let held = &self.playables[index];
            let Some(motion) = &held.motion else { continue };
            let version = self.server.generation(&motion.handle);
            if version == motion.version {
                continue;
            }
            let read = self.read_motion(held.look.kind, &motion.handle, &held.rig);
            let Some(motion) = self.playables[index].motion.as_mut() else { continue };
            motion.version = version;
            match read {
                Ok(read) => {
                    motion.motion = read;
                    changed = true;
                }
                Err(error) => {
                    tracing::warn!(target: LOG_TARGET, error, "a playable kind keeps the motion it had");
                }
            }
        }
        changed
    }

    /// The character motion `handle` holds, for the playable kind `kind`, whose rig is `rig`: refused if it
    /// doesn't read or its cloth names a chain the rig lacks.
    fn read_motion(
        &self,
        kind: AssetId,
        handle: &Handle<Motion>,
        rig: &Handle<CharacterRig>,
    ) -> Result<sapphire_anim::CharacterMotion, String> {
        let failed = |error: &dyn std::fmt::Display| format!("playable kind {kind}'s motion: {error}");
        let cooked = self.server.get(handle).ok_or_else(|| failed(&"it isn't loaded"))?;
        let motion = sapphire_anim::CharacterMotion::from_cooked(cooked).map_err(|error| failed(&error))?;
        if let Some(rig) = self.server.get(rig) {
            motion.check_rig(rig).map_err(|error| failed(&error))?;
        }
        Ok(motion)
    }

    /// Makes `motion` what a character built from here moves by. What stands already takes it from
    /// `Scene::set_character_motion`.
    pub fn set_character_motion(&mut self, motion: sapphire_anim::CharacterMotion) {
        self.character_motion = motion;
    }

    /// How a character built from here places its feet and turns its head: the shipped document, unless a
    /// game said otherwise. A fight's simulation holds its own copy, which its bodies run on.
    pub fn body_tuning(&self) -> &sapphire_anim::BodyTuning {
        &self.body_tuning
    }

    /// Makes `tuning` how a character built from here places its feet and turns its head. What stands
    /// already takes it from `Scene::set_body_tuning`.
    pub fn set_body_tuning(&mut self, tuning: sapphire_anim::BodyTuning) {
        self.body_tuning = tuning;
    }

    /// The asset server's budgets on quality tier `tier` (M5 M2): its class's, with the tier's zone texture
    /// pool (§3.4), which split textures' tails and levels share, so a phone's tier previewed on a desktop
    /// loads as the phone would.
    pub fn tier_budgets(tier: &QualityTier) -> AssetBudgets {
        let pool = u64::from(tier.texture_pool_mib) << 20;
        AssetBudgets::for_form_factor(tier.id.class()).with_resident(AssetKind::Texture, pool)
    }

    /// Loads within quality tier `tier`'s budgets ([`Self::tier_budgets`]) from here on: what's over a budget
    /// now is trimmed from the next [`Self::update`] onward. The stage calls it when it takes a tier's renderer.
    pub fn set_tier(&mut self, tier: &QualityTier) {
        let budgets = Self::tier_budgets(tier);
        self.tier_pool = budgets.resident(AssetKind::Texture);
        self.preparing_pool = None;
        let budgets = budgets.with_resident(AssetKind::Texture, self.installable_pool());
        if *self.server.budgets() != budgets {
            tracing::info!(target: LOG_TARGET, tier = tier.id.name(), ?budgets, "asset budgets for the tier");
            self.server.set_budgets(budgets);
        }
        // The streamer's pool and raise budget follow the tier's: the next update lowers to the pool first,
        // then raises within it.
        self.texture_raise = u64::from(tier.texture_raise_kib) << 10;
        self.set_texture_streaming(self.gpu.levels.streaming().is_some());
        // The zone's impostor atlases from the tier's top (M6 W16b): the next update holds them whole or lets their
        // top go, and the field takes them again as they rise or lower.
        self.zone_field.set_atlas_top(crate::zone_field::atlas_top(tier.id));
    }

    /// Starts the IO thread on the app's content root, mounts the shared pack and starts loading
    /// the character (`character`, a mesh's ID, or a playable kind's, whose mesh it is: [`CHARACTER`] unless
    /// the scene wants another),
    /// within the budgets of the device's class until a tier's are set ([`Self::set_tier`]). The scene's
    /// sky is the sky material `sky`
    /// ([`SKY`] unless the scene wants another), loaded when asked for.
    pub fn new(host: &Host, character: AssetId, sky: AssetId) -> Result<Self, AppInitError> {
        let stopwatch = Stopwatch::start();
        let content = host.content();
        let missing = |error: &dyn std::fmt::Display| {
            AppInitError::msg(format!(
                "{error} (content root {:?}; cook it with `cargo xtask content`)",
                content.root()
            ))
        };
        let io = IoThread::start(content.clone()).map_err(|error| missing(&error))?;
        let budgets = AssetBudgets::for_form_factor(host.system_info().device_class);
        let io = Arc::new(io);
        let packs = PlatformPacks(io.clone());
        #[cfg(feature = "dev")]
        let live_packs = Arc::new(LivePacks::new(packs));
        #[cfg(feature = "dev")]
        let mut server = AssetServer::new(live_packs.clone(), budgets);
        #[cfg(not(feature = "dev"))]
        let mut server = AssetServer::new(packs, budgets);
        #[cfg(not(feature = "dev"))]
        {
            let release = content
                .read(manifest::FILE_NAME)
                .map_err(|error| missing(&error))
                .and_then(|bytes| Manifest::read(&bytes).map_err(|error| missing(&error)))?;
            server.mount_only_released(&release);
        }
        server.mount_now(PACK).map_err(|error| missing(&error))?;
        let character_asked = character;
        let character_id = character_mesh(&mut server, character).map_err(AppInitError::msg)?;
        let character = server.load_with(character_id, LoadPriority::Critical).map_err(AppInitError::msg)?;
        tracing::info!(target: LOG_TARGET, pack = PACK, elapsed = ?stopwatch.elapsed(), ?budgets, "content mounted");
        let mut content = Self::over_server(
            server,
            character_id,
            character,
            sky,
            #[cfg(feature = "dev")]
            live_packs,
        );
        content.character_asked = character_asked;
        content.io = Some(io);
        Ok(content)
    }

    /// With nothing uploaded yet, over a `server` that's loading the character.
    pub fn over_server(
        server: AssetServer,
        character_id: AssetId,
        character: Handle<Mesh>,
        sky_id: AssetId,
        #[cfg(feature = "dev")] live_packs: Arc<LivePacks>,
    ) -> Self {
        Self {
            gpu: GpuAssets::new(character_id, false),
            character_motion: sapphire_anim::CharacterMotion::shipped().clone(),
            body_tuning: *sapphire_anim::BodyTuning::shipped(),
            voice_language: String::new(),
            io: None,
            character_id,
            character_asked: character_id,
            character,
            #[cfg(feature = "samples")]
            swatches: Vec::new(),
            #[cfg(feature = "samples")]
            layer_samples: Vec::new(),
            #[cfg(feature = "samples")]
            face_head: None,
            #[cfg(feature = "samples")]
            courtyard: None,
            fog_cards: Vec::new(),
            #[cfg(feature = "samples")]
            foliage: Vec::new(),
            #[cfg(feature = "samples")]
            hard_edges: None,
            #[cfg(feature = "samples")]
            probes: None,
            town: Vec::new(),
            zone_field: ZoneField::default(),
            left_out_of_zones: None,
            zone_probes: None,
            whole_meshes: Vec::new(),
            texture_pool: None,
            tier_pool: server.budgets().resident(AssetKind::Texture),
            preparing_pool: None,
            texture_raise: sapphire_render::DEFAULT_MIP_BUDGET,
            zone_sky: None,
            zone_reflections: None,
            zone_terrain: None,
            ground: ZoneGround::Terrain,
            asked_look: None,
            zone_drawn: None,
            laid_weather: LaidWeather::default(),
            zone_water: Vec::new(),
            zone_water_materials: Vec::new(),
            zone_twin: Vec::new(),
            water_source: None,
            zone_names: None,
            ground_again: None,
            stand_ins_moved: false,
            layout_zone: false,
            layout_sets: Vec::new(),
            water_stamp: 0,
            reflection_probes: true,
            water: true,
            sea_draw: Some(SeaDraw::Grid),
            probe_grids: true,
            precipitation: true,
            stream_pace: StreamPace::Clock,
            fog_volumes: true,
            far_land: true,
            storm_sky: true,
            sky_optics: true,
            beams: true,
            footprints: true,
            shedding: true,
            froxels: None,
            zone_prewarms: Vec::new(),
            zone_prewarm_time: std::time::Duration::ZERO,
            warm_up: WarmUpProgress::default(),
            playables: Vec::new(),
            character_kind: None,
            character_switched: false,
            clip: None,
            clip_version: 0,
            graphs: Vec::new(),
            source_revision_clock: Cell::new(0),
            sky_id,
            sky: None,
            server,
            #[cfg(feature = "dev")]
            live_packs,
            #[cfg(feature = "dev")]
            graph_files: Vec::new(),
            #[cfg(feature = "dev")]
            stock_inputs_locked: false,
        }
    }

    /// One frame of loading: applies finished reads and decodes, frees what the server unloaded,
    /// and uploads what is ready within the frame's budget.
    pub fn update(&mut self, renderer: &mut Renderer, gpu: &GpuContext) {
        // First, while the renderer holds what the frame it recorded drew.
        self.gpu.levels.estimate(renderer);
        if self.stream_pace == StreamPace::Steps {
            self.land_loads();
        }
        self.server.update();
        self.prewarm_next_zones(renderer);
        for unloaded in self.server.take_unloaded() {
            self.gpu.unload(unloaded);
        }
        self.gpu.free_stale(renderer);
        let assets = &mut self.gpu;
        self.server.upload(|upload| assets.upload(upload, renderer, gpu));
        self.follow_zone_water(renderer);
        self.follow_zone_names(renderer);
        self.gpu.follow_wanted_grid(&self.server, self.zone_probes.as_ref(), renderer);
        self.gpu.follow_wanted_reflections(renderer);
        self.gpu.follow_water_looks(renderer);
        self.gpu.follow_sea(renderer);
        self.follow_terrain(renderer);
        if std::mem::take(&mut self.gpu.water_changed) {
            self.water_stamp += 1;
        }
        let (meshes, textures, levels) = (&self.gpu.meshes, &self.gpu.textures, &mut self.gpu.levels);
        let mesh = |id| meshes.get(&id).map(|held| held.object.handle);
        let texture = |id| textures.get(&id).map(|held| &held.object);
        if self.zone_field.zone_on_stage && !self.layout_zone {
            self.zone_field.follow_foliage(&self.server);
        }
        self.zone_field.update(&mut self.server, mesh, texture, levels, renderer);
        self.gpu.hold_whole(&self.whole_meshes);
        self.gpu.follow_levels(&mut self.server, renderer, false);
        self.commit_texture_pool();
        self.follow_field_atlases(renderer);
        self.gpu.follow_give_back(renderer);
    }

    /// Gives the foliage field its kinds' impostor atlases again where a texture under one rose or lowered (M6
    /// W16b): after the levels follow, so the frame that draws a raise draws it through the field too.
    fn follow_field_atlases(&mut self, renderer: &mut Renderer) {
        let textures = &self.gpu.textures;
        self.zone_field.follow_atlases(&|id| textures.get(&id).map(|held| &held.object), renderer);
    }

    /// Waits for every read and decode in flight ([`StreamPace::Steps`]): what the last frame asked
    /// for, its zone's meshes above all, is then applied by this update and uploaded within its budget, on the
    /// frame its steps say rather than when the machine's reads finish, while what lands fits the tier's
    /// `upload_per_frame`: past it, which assets wait for the next frame follows the order the reads finished in.
    /// Its waits are by design, as a capture's textures' are, so they're aside from play (exit test 2's count). A
    /// wait that gives up warns, and `sapphire_testkit counts` fails the walk on it.
    fn land_loads(&mut self) {
        let _aside = sapphire_core::frame_loads::Aside::begin();
        while self.server.wait(LANDS_WITHIN) {}
        let in_flight = self.server.stats().reads_in_flight;
        if in_flight > 0 {
            tracing::warn!(target: LOG_TARGET, in_flight, "reads still in flight after an update's wait for them");
        }
    }

    /// Streams textures by what the views draw (`true`, M5 M5), inside the tier's zone texture pool
    /// ([`Self::set_tier`]) or the one a run set ([`Self::set_texture_pool`]); or (`false`, the default) wants
    /// every texture a material on the renderer binds whole, as a capture must. See the `texture_levels`
    /// module.
    pub fn set_texture_streaming(&mut self, on: bool) {
        let streaming = on.then(|| TextureStreaming { pool: self.texture_pool(), raise: self.texture_raise });
        if self.gpu.levels.streaming() != streaming {
            tracing::info!(target: LOG_TARGET, ?streaming, "texture streaming");
            self.gpu.levels.set_streaming(streaming);
            if !on {
                self.commit_texture_pool();
            }
        }
    }

    /// The pool the streamer holds textures within: the tier's zone texture pool, or with `Some(bytes)` that
    /// many bytes. The streamer plans against a reduction immediately and commits
    /// the server budget once the levels fit. `None` goes back to the tier's.
    pub fn set_texture_pool(&mut self, bytes: Option<u64>) {
        self.texture_pool = bytes;
        self.commit_texture_pool();
        self.set_texture_streaming(self.gpu.levels.streaming().is_some());
    }

    fn texture_pool(&self) -> u64 {
        self.texture_pool.or(self.preparing_pool).unwrap_or(self.tier_pool)
    }

    fn installable_pool(&self) -> u64 {
        let active = self.server.budgets().resident(AssetKind::Texture);
        let target = self.texture_pool.unwrap_or(self.tier_pool);
        if target < active
            && self.gpu.levels.streaming().is_some()
            && !self.gpu.levels.fits(&self.server, target)
        {
            active
        } else {
            target
        }
    }

    fn commit_texture_pool(&mut self) {
        let budgets = self.server.budgets();
        let pool = self.installable_pool();
        if pool != budgets.resident(AssetKind::Texture) {
            self.server.set_budgets(budgets.with_resident(AssetKind::Texture, pool));
        }
    }

    /// A ready tier waits while its texture pool drains. The renderer and server
    /// keep the old tier until the switch. Cancelling the build restores its plan.
    pub(crate) fn prepare_tier_pool(&mut self, tier: Option<&QualityTier>) -> bool {
        let streaming = self.gpu.levels.streaming().is_some();
        let target = tier
            .map(|tier| u64::from(tier.texture_pool_mib) << 20)
            .filter(|&pool| streaming && self.texture_pool.is_none() && pool < self.tier_pool);
        if self.preparing_pool != target {
            self.preparing_pool = target;
            self.set_texture_streaming(streaming);
        }
        target.is_none_or(|pool| self.gpu.levels.fits(&self.server, pool))
    }

    /// Holds the textures of `meshes` (the renderer's) whole from the next update on, whatever the views read
    /// of them, and lets the meshes held before stream again: the party, an inset's or a close-up's framed
    /// characters, a timeline's next shot, asked for ahead so it opens sharp (M5 M5). It replaces the last
    /// call's set; the pool still bounds them, last of all.
    pub fn keep_textures_whole(&mut self, meshes: impl IntoIterator<Item = MeshHandle>) {
        self.whole_meshes.clear();
        self.whole_meshes.extend(meshes);
    }

    /// What the streamer did at the last update and holds (rule R9).
    #[must_use]
    pub fn texture_streaming_stats(&self) -> TextureStreamingStats {
        let mut stats = self.gpu.levels.stats();
        if let Some(plan) = self.gpu.levels.streaming() {
            stats.pool = self.server.budgets().resident(AssetKind::Texture);
            stats.pending_pool = (plan.pool < stats.pool).then_some(plan.pool);
        }
        stats
    }

    /// Where a raise writes its levels into staging: by an IO worker across frames (the default), or on the frame's
    /// thread, as before M6 J4 (the bench's arm). It outlasts a renderer.
    pub fn set_raise_staging(&mut self, staging: RaiseStaging) {
        self.gpu.levels.set_raise_staging(staging);
    }

    /// When the streamer lowers a texture the views read more coarsely: only for the pool, keeping its levels while
    /// the pool has room (the default), or on M5's schedule (the bench's arm; M6 J4c). It outlasts a renderer.
    pub fn set_texture_lowers(&mut self, lowers: TextureLowers) {
        self.gpu.levels.set_lowers(lowers);
    }

    /// Starts the streamer's completed waits over ([`crate::TextureWaits`]), as a bench does at each phase's
    /// start; waits open now go on, and land in the histogram they end in, with their whole length.
    pub fn start_texture_waits_over(&mut self) {
        self.gpu.levels.start_waits_over();
    }

    /// Opens a bench's walk as a zone's arrival (M5 Z2): the game loads a zone's first view under a trip's wipe,
    /// and a walk from its first tick has no wipe, so until [`Self::end_texture_arrival`] the levels raise at
    /// the wipe's budget ([`crate::ARRIVAL_RAISE`]) and the waits that open are the arrival's, counted apart
    /// ([`crate::TextureStreamingStats::arrival`]). Nothing is held: the walk's frames go on as they would.
    pub fn open_textures_as_arrival(&mut self) {
        self.gpu.levels.open_as_arrival();
    }

    /// Ends the arrival [`Self::open_textures_as_arrival`] opened, once the zone has arrived
    /// ([`crate::Scene::zone_arrived`]): from here a wait is a surface newly in view.
    pub fn end_texture_arrival(&mut self) {
        self.gpu.levels.end_arrival();
    }

    /// Whether an arrival [`Self::open_textures_as_arrival`] opened goes on.
    #[must_use]
    pub fn textures_arriving(&self) -> bool {
        self.gpu.levels.opening()
    }

    /// Each texture on the renderer's wanted, resident and tail tops and its debt, in ID order: what the scale
    /// views show (m5-plan X1).
    pub fn texture_levels(&self) -> impl Iterator<Item = (AssetId, TextureLevelState)> + '_ {
        self.gpu.levels.states(&self.gpu.textures)
    }

    /// The streamed textures' tops, for the renderer's texture view (M5 X1,
    /// [`Renderer::set_texture_tops`]): each texture the streamer streams this frame, the top wanted
    /// and the one on the GPU; none with streaming off, where every texture is whole.
    pub fn streamed_tops(&self) -> impl Iterator<Item = (AssetId, StreamedTops)> + '_ {
        self.gpu.levels.streamed_tops(&self.gpu.textures)
    }

    /// Brings every texture on `renderer` to the top wanted of it before a frame draws, loading and
    /// raising without the frame's budgets: a capture's, which must see every texture whole as a load
    /// left it before textures streamed (M5 M4). The levels' loads drain the server's upload queue as
    /// any finished load does. A level that fails, or doesn't come within half a minute, leaves its texture
    /// under it, with a warning. While the streamer is on, each texture goes to the top it plans for it,
    /// within the pool, from the coverage of the frame drawn last instead (a capture that streams, M5 M5).
    pub fn finish_texture_levels(&mut self, renderer: &mut Renderer, gpu: &GpuContext) {
        self.raise_for_capture(renderer, gpu);
        // The foliage field's impostor atlases from the tops they rose to (M6 W16b).
        self.follow_field_atlases(renderer);
    }

    /// [`Self::finish_texture_levels`]' loads and raises.
    fn raise_for_capture(&mut self, renderer: &mut Renderer, gpu: &GpuContext) {
        let stopwatch = Stopwatch::start();
        let streaming = self.gpu.levels.streaming().is_some();
        loop {
            self.gpu.follow_levels(&mut self.server, renderer, true);
            self.commit_texture_pool();
            if self.gpu.levels.settled(&self.gpu.textures) {
                if streaming {
                    let stats = self.gpu.levels.stats();
                    tracing::info!(
                        target: LOG_TARGET,
                        resident = stats.resident,
                        pool = stats.pool,
                        wanted = stats.wanted,
                        in_debt = stats.in_debt,
                        over_pool = stats.over_pool,
                        "textures at the streamer's plan for a capture"
                    );
                }
                return;
            }
            let waiting = self.gpu.levels.waiting();
            // The streamer starts and lowers so many textures a pass: another pass goes on while one did.
            let stuck = waiting.is_empty() && !(streaming && self.gpu.levels.progressed());
            if stuck || stopwatch.elapsed() > std::time::Duration::from_secs(30) {
                tracing::warn!(target: LOG_TARGET, waiting = waiting.len(), streaming, "textures aren't at their tops for a capture");
                return;
            }
            for handle in waiting {
                let assets = &mut self.gpu;
                if let Err(error) = self.server.finish(&handle, |upload| assets.upload(upload, renderer, gpu))
                {
                    tracing::warn!(target: LOG_TARGET, id = %handle.id(), %error, "a texture level didn't load");
                }
            }
            for unloaded in self.server.take_unloaded() {
                self.gpu.unload(unloaded);
            }
        }
    }

    /// Asks for texture `id` at level `top` of its levels from now on (M5's seam): 0 is the whole texture,
    /// and its tail's top the least it holds. A wanted top under the texture's raises it as its levels load
    /// and arrive, one new texture a frame within the renderer's budget; one over it lowers it at the next
    /// [`Self::update`], giving its dropped levels back to the asset server. `None` gives it back to the
    /// stage's choice: the whole texture while a material on the renderer binds it. Either way a texture no
    /// material binds goes to its tail. The ask outlasts the texture and the renderer.
    pub fn want_texture_top(&mut self, id: AssetId, top: Option<u32>) {
        self.gpu.levels.ask(id, top);
    }

    /// Whether every texture on the renderer is at the top wanted of it: what a capture's stage
    /// ([`crate::Stage::capture_textures`]) holds before each frame draws, and a game's reaches a frame or a few after
    /// a material binds its textures, as their levels load.
    #[must_use]
    pub fn textures_settled(&self) -> bool {
        self.gpu.levels.settled(&self.gpu.textures)
    }

    /// Whether a trip's arrival may lift its wipe as far as streamed textures go (M5 Z2): every texture on the
    /// renderer at the streamer's plan for the frame drawn under the wipe, so the first view opens at its levels
    /// rather than waiting for them in play; at once with streaming off or a pool too small for the tails.
    /// While a trip arrives the levels raise at [`crate::ARRIVAL_RAISE`] a frame, and at the tier's budget
    /// again from [`Self::end_giving_back`].
    #[must_use]
    pub fn textures_at_plan(&self) -> bool {
        let textures = &self.gpu.textures;
        self.gpu
            .levels
            .at_plan(|id| textures.get(&id).map(|held| crate::texture_levels::Shape::of(&held.object)))
    }

    /// Texture `id`'s top on the renderer, and its tail's (the deepest it goes), if it's there.
    #[must_use]
    pub fn texture_top(&self, id: AssetId) -> Option<(u32, u32)> {
        self.gpu.textures.get(&id).map(|held| (held.object.top(), held.object.above()))
    }

    /// Whether the mesh pool has given back what the zone a trip left held (M5 D9): true once a renderer
    /// compacting since the arrival is at its floor, with what the new zone has uploaded so far, and when no
    /// trip is arriving. [`Self::end_giving_back`] ends it.
    #[must_use]
    pub fn meshes_given_back(&self) -> bool {
        matches!(self.gpu.give_back, GiveBack::Idle | GiveBack::Asked { at_floor: true })
    }

    /// Asks the mesh pool to give back what a zone just closed held, as a trip's arrival does
    /// ([`Scene::close_zone`](crate::Scene::close_zone) with no zone after it): the frees reach the renderer
    /// at the next update, which asks for the compaction, and [`Self::meshes_given_back`] says when the pool
    /// is at its floor. A bench's way to hold exit test 2's floor where the zone has no exit (M5 Z2).
    pub fn give_back_meshes(&mut self) {
        self.gpu.give_back = GiveBack::Arrived;
    }

    /// The trip's over: the pool stops being asked to compact, and uploads from here grow it as they need.
    pub fn end_giving_back(&mut self) {
        self.gpu.give_back = GiveBack::Idle;
    }

    /// Loads until the character is on `renderer`, then returns its mesh and bounds: the load
    /// screen the sandbox has at startup and after a renderer rebuild.
    pub fn character(
        &mut self,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<(MeshHandle, [[f32; 3]; 2]), AppInitError> {
        let stopwatch = Stopwatch::start();
        // Asking again tries a character that failed before (a read or upload that failed once).
        self.character =
            self.server.load_with(self.character_id, LoadPriority::Critical).map_err(AppInitError::msg)?;
        let assets = &mut self.gpu;
        let loaded = self.server.finish(&self.character, |upload| assets.upload(upload, renderer, gpu));
        // Unloads during the wait free only the copies they name: newer uploads have new slots.
        for unloaded in self.server.take_unloaded() {
            self.gpu.unload(unloaded);
        }
        loaded.map_err(|error| AppInitError::msg(format!("the character didn't load: {error}")))?;
        let GpuMesh { handle: mesh, bounds, .. } =
            self.gpu.meshes.get(&self.character_id).expect("a ready mesh was uploaded here").object;
        let stats = self.server.stats();
        tracing::info!(
            target: LOG_TARGET,
            id = %self.character_id,
            elapsed = ?stopwatch.elapsed(),
            assets = stats.assets,
            resident = ?stats.resident,
            "character ready"
        );
        Ok((mesh, bounds))
    }

    /// Keeps a copy of the character's mesh from its next upload on, for meshes derived from it
    /// (the stage's figure and pedestal). Call before [`Self::character`].
    pub fn keep_character_mesh(&mut self) {
        self.gpu.keep_character = true;
        // Its decodes make it, off the frame's thread, from the next read on.
        self.server.keep_mesh_copy(self.character_id);
    }

    /// Shows `watcher` what's uploaded from now on. Call before [`Self::character`].
    pub fn watch_uploads(&mut self, watcher: Box<dyn UploadWatcher>) {
        self.gpu.watcher = Some(watcher);
    }

    /// The watcher [`Self::watch_uploads`] was given, if it's a `W`.
    pub fn upload_watcher<W: UploadWatcher>(&self) -> Option<&W> {
        let watcher: &dyn std::any::Any = self.gpu.watcher.as_deref()?;
        watcher.downcast_ref()
    }

    /// Changes the anime character materials it uploads from now on by `overrides`
    /// (`--hair-shadow-softness`, `--hair-transmission`, M1 C8): the face test head's and the
    /// look-dev character's. Call before loading them.
    pub fn override_materials(&mut self, overrides: MaterialOverrides) {
        self.gpu.overrides = overrides;
    }

    /// Makes the stage's meshes from the character, on `renderer`: a new version of it replaces them, and
    /// the scene hears of that ([`Self::take_new_studio`]).
    pub fn studio_meshes(&mut self, renderer: &mut Renderer) -> Result<StudioMeshes, AppInitError> {
        let character = self
            .gpu
            .character_mesh
            .as_mut()
            .ok_or_else(|| AppInitError::msg("the character isn't loaded"))?;
        let meshes = studio::upload_studio(renderer, character)?;
        self.gpu.copies.studio = Some(meshes);
        Ok(meshes)
    }

    /// Makes the rim rig's meshes from the character, on `renderer`: a new version of it replaces its
    /// figure. The row stays where it stands, for the camera framing it.
    pub fn rim_rig_meshes(&mut self, renderer: &mut Renderer) -> Result<RimRigMeshes, AppInitError> {
        let character = self
            .gpu
            .character_mesh
            .as_mut()
            .ok_or_else(|| AppInitError::msg("the character isn't loaded"))?;
        let meshes = rims::upload_rig(renderer, character)?;
        self.gpu.copies.rim_figure = Some(meshes.figure);
        Ok(meshes)
    }

    /// The stage's meshes and the character's bounds, if a new version of the character has replaced them
    /// since the last call, which the stage's pieces stand by.
    pub(crate) fn take_new_studio(&mut self) -> Option<(StudioMeshes, [[f32; 3]; 2])> {
        std::mem::take(&mut self.gpu.studio_replaced).then_some(())?;
        let bounds = self.gpu.meshes.get(&self.character_id)?.object.bounds;
        Some((self.gpu.copies.studio?, bounds))
    }

    /// The character's mesh as last uploaded, if [`Self::keep_character_mesh`] asked for it.
    pub(crate) fn character_mesh(&self) -> Option<&Mesh> {
        self.gpu.character_mesh.as_ref()
    }

    /// Whether a mesh was replaced in place since the last call (hot reload, live link, or a new
    /// version sent to a renderer that was kept): the renderer starts its instances over in their
    /// bind pose. A new renderer's meshes aren't: its scene is sent everything anyway.
    pub(crate) fn take_meshes_replaced(&mut self) -> bool {
        std::mem::take(&mut self.gpu.meshes_replaced)
    }

    /// Whether the character has come to draw as another kind ([`Self::draw_character_as`]), or the mesh, rig
    /// or skeleton of the kind it draws as has a new version, since the last call or since
    /// [`Self::load_playable`], whichever way it came; they may land frames apart. Always false while it draws
    /// as no kind. Allocates nothing.
    pub(crate) fn take_character_changed(&mut self) -> bool {
        let switched = std::mem::take(&mut self.character_switched);
        let Some(kind) = self.character_kind else { return switched };
        let Some(versions) = self.playable_versions(kind) else { return switched };
        let Some(held) = self.playables.iter_mut().find(|held| held.look.kind == kind) else {
            return switched;
        };
        std::mem::replace(&mut held.versions, versions) != versions || switched
    }

    /// The versions the playable kind `kind`'s mesh, rig and skeleton are at, once it's loaded.
    pub fn playable_versions(&self, kind: AssetId) -> Option<(u32, u32, u32)> {
        let held = self.held_playable(kind)?;
        let skeleton = held.skeleton.as_ref().map_or(0, |skeleton| self.server.generation(skeleton));
        let mesh = held
            .mesh
            .as_ref()
            .map_or_else(|| self.server.generation(&self.character), |mesh| self.server.generation(mesh));
        Some((mesh, self.server.generation(&held.rig), skeleton))
    }

    /// The mesh the playable kind `kind` draws with on the renderer, once it's loaded and there: its own, or
    /// the character's, or the variant of it the kind wears ([`Self::wear`], M6 W19).
    #[must_use]
    pub fn playable_mesh_on_renderer(&self, kind: AssetId) -> Option<MeshHandle> {
        let held = self.held_playable(kind)?;
        match &held.worn {
            Some((look, _)) => self.gpu.variants.get(look).map(|held| held.object),
            None => self.mesh_on_renderer(held.look.mesh),
        }
    }

    /// The parts a look whose mesh on the renderer is `mesh` attaches (M6 W19b): none for a mesh that isn't a look's,
    /// or a look that attaches none. What the scene holds on the joints of a character that draws with `mesh`.
    #[must_use]
    pub fn parts_of(&self, mesh: MeshHandle) -> &[WornPart] {
        self.gpu.variant_parts.get(&mesh).map_or(&[], |parts| parts)
    }

    /// Worn mesh replacements in upload order. A show updates its inactive party members before
    /// the scene consumes these replacements for the character on screen.
    #[must_use]
    pub fn replaced_looks(&self) -> &[(MeshHandle, MeshHandle)] {
        &self.gpu.replaced_looks
    }

    /// The looks' meshes a new version replaced since the last call (a worn look's hot reload, M6 W19b), each old
    /// mesh with its new one, in the order they came: the old one is freed, so a character drawing it draws the new
    /// one, and holds the new one's parts ([`Self::parts_of`]). Allocates nothing when there are none.
    pub(crate) fn take_replaced_looks(&mut self) -> Vec<(MeshHandle, MeshHandle)> {
        std::mem::take(&mut self.gpu.replaced_looks)
    }

    /// The look the playable kind `kind` wears ([`Self::wear`]): a variant's ID, or `None` for its own (or a kind
    /// not loaded).
    #[must_use]
    pub fn worn(&self, kind: AssetId) -> Option<AssetId> {
        Some(self.held_playable(kind)?.worn.as_ref()?.0)
    }

    /// Dresses the playable kind `kind`, which [`Self::load_playable`] has loaded, in `look` (M6 W19): one of the
    /// looks its document lists, a costume or skin variant of its mesh, or `None` for its own. Loads the variant,
    /// with its materials and their textures and the meshes of the parts it attaches (M6 W19b), until it's on
    /// `renderer` (the base is the kind's, already there), and lets go of the look it wore before, its parts with
    /// it: only the look a kind wears is resident beside its own mesh.
    /// [`Self::playable_mesh_on_renderer`] then gives the mesh it draws, which the stage's
    /// [`Stage::wear`](crate::Stage::wear) puts on the scene's character. What its looks draw through is in the
    /// packs' pipeline keys (`sapphire_assets::PipelineKey::of_variant`), which a load prewarms, so a look worn
    /// after the load builds no pipeline. Nothing the simulation reads changes.
    ///
    /// # Errors
    ///
    /// If no playable kind `kind` is loaded, its document lists no look `look`, the look doesn't load, or a part it
    /// attaches is on a joint the kind's skeleton lacks (named with the part): the kind wears what it wore.
    pub fn wear(
        &mut self,
        kind: AssetId,
        look: Option<AssetId>,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<(), AppInitError> {
        let held = self
            .held_playable(kind)
            .ok_or_else(|| AppInitError::msg(format!("no playable kind {kind} is loaded")))?;
        if held.worn.as_ref().map(|(worn, _)| *worn) == look {
            return Ok(());
        }
        if let Some(look) = look
            && !held.look.looks.contains(&look)
        {
            return Err(AppInitError::msg(format!("playable kind {kind} lists no look {look}")));
        }
        let worn = match look {
            Some(id) => {
                let failed = |error: &dyn std::fmt::Display| {
                    AppInitError::msg(format!("playable kind {kind}'s look {id} didn't load: {error}"))
                };
                let handle = self
                    .server
                    .load_with::<Variant>(id, LoadPriority::Critical)
                    .map_err(|error| failed(&error))?;
                let assets = &mut self.gpu;
                let loaded = self.server.finish(&handle, |upload| assets.upload(upload, renderer, gpu));
                let on_renderer = self.gpu.variants.contains_key(&id);
                let loaded = loaded.map_err(|error| error.to_string()).and_then(|()| {
                    on_renderer.then_some(()).ok_or_else(|| "it isn't on the renderer".to_owned())
                });
                // Each part on a joint the kind's skeleton has (M6 W19b), as its weapon is: the cook resolved its
                // name against the base's skeleton, so a part past it is a cook of another skeleton.
                let joints = self.skeleton_of(kind).map(|skeleton| skeleton.names.len());
                let loaded = loaded.and_then(|()| match (self.server.get(&handle), joints) {
                    (Some(variant), Some(joints)) => parts_on_joints(variant, joints),
                    _ => Ok(()),
                });
                if let Err(error) = loaded {
                    drop(handle);
                    self.server.unload_with_dependencies(id);
                    for unloaded in self.server.take_unloaded() {
                        self.gpu.unload(unloaded);
                    }
                    return Err(failed(&error));
                }
                Some((id, handle))
            }
            None => None,
        };
        let held = self.playables.iter_mut().find(|held| held.look.kind == kind).expect("found above");
        // The look it wore goes now, with whatever only it held (its materials and their textures), rather than
        // staying cached until a trim.
        let previous = std::mem::replace(&mut held.worn, worn).map(|(previous, handle)| {
            drop(handle);
            previous
        });
        if let Some(previous) = previous {
            self.server.unload_with_dependencies(previous);
        }
        for unloaded in self.server.take_unloaded() {
            self.gpu.unload(unloaded);
        }
        Ok(())
    }

    /// The playable kind `kind`, once [`Self::load_playable`] has loaded it.
    fn held_playable(&self, kind: AssetId) -> Option<&HeldPlayable> {
        self.playables.iter().find(|held| held.look.kind == kind)
    }

    /// Keeps the playable kind `kind`'s springs' clearance `fit` (`None`: it doesn't fit one) while the
    /// character draws as another kind (M5 C8), so that drawing as `kind` again doesn't fit it again on that
    /// frame, which is tens of milliseconds for the heroine (M4 H4).
    pub(crate) fn keep_fit(&mut self, kind: AssetId, fit: Option<HeroineClearance>) {
        let Some(versions) = self.playable_versions(kind) else { return };
        if let Some(held) = self.playables.iter_mut().find(|held| held.look.kind == kind) {
            held.fit = Some(KeptFit { fit, versions });
        }
    }

    /// The clearance fit kept for the playable kind `kind` ([`Self::keep_fit`]), once: `Some(None)` for a kind
    /// it doesn't fit, and `None` when there's none kept or its mesh, rig or skeleton has a new version since.
    pub(crate) fn take_fit(&mut self, kind: AssetId) -> Option<Option<HeroineClearance>> {
        let versions = self.playable_versions(kind)?;
        let kept = self.playables.iter_mut().find(|held| held.look.kind == kind)?.fit.take()?;
        (kept.versions == versions).then_some(kept.fit)
    }

    /// What draws the playable kind `kind`, from its cooked document (M5 C8), as `enemy::Look::of` reads a
    /// kind of enemy's: what [`Self::load_playable`] then loads.
    ///
    /// # Errors
    ///
    /// If no mounted pack holds a playable kind `kind`, or it doesn't read.
    pub fn playable_look(&mut self, kind: AssetId) -> Result<PlayableLook, String> {
        match self.server.kind_of(kind) {
            Some(AssetKind::Playable) => read_playable(&mut self.server, kind),
            Some(other) => Err(format!("{kind} is a {other}, not a playable kind")),
            None => Err(format!("no playable kind {kind} is in the mounted packs")),
        }
    }

    /// What draws the playable kind `kind`, once [`Self::load_playable`] has loaded it.
    #[must_use]
    pub fn playable(&self, kind: AssetId) -> Option<&PlayableLook> {
        self.held_playable(kind).map(|held| &held.look)
    }

    /// The playable kind the character draws as, once [`Self::draw_character_as`] has said.
    #[must_use]
    pub fn character_kind(&self) -> Option<AssetId> {
        self.character_kind
    }

    /// What draws the character, once it draws as a playable kind.
    #[must_use]
    pub fn character_look(&self) -> Option<&PlayableLook> {
        self.playable(self.character_kind?)
    }

    /// Makes the character draw as the playable kind `kind` from now on, which [`Self::load_playable`] has
    /// loaded: what everything that poses it looks it up by. From another kind, such as a party's swap to a
    /// member of another kind (M5 C8), that's a new character: [`Self::take_character_changed`] says so, and
    /// the scene poses it anew. Its mesh is the show's to give the scene ([`Self::playable_mesh_on_renderer`]).
    ///
    /// # Errors
    ///
    /// If no playable kind `kind` is loaded.
    pub fn draw_character_as(&mut self, kind: AssetId) -> Result<(), String> {
        let held = self.held_playable(kind).ok_or_else(|| format!("no playable kind {kind} is loaded"))?;
        let kind = held.look.kind;
        self.character_switched |= self.character_kind.is_some_and(|was| was != kind);
        self.character_kind = Some(kind);
        Ok(())
    }

    /// Loads the shader swatches' materials, with the textures they name, until they are on
    /// `renderer`, and returns their handles, top to bottom: the load screen of `--swatches`.
    /// They stay loaded from then on.
    #[cfg(feature = "samples")]
    pub(crate) fn swatch_materials(
        &mut self,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<[MaterialHandle; SWATCHES], AppInitError> {
        let mut kept = std::mem::take(&mut self.swatches);
        let materials = self.materials(swatches::MATERIALS, &mut kept, renderer, gpu, "swatch");
        self.swatches = kept;
        materials
    }

    /// Loads the material layer samples' materials (M1 C7), with the textures they name, until
    /// they are on `renderer`, and returns their handles in [`layers::MATERIALS`] order: the load
    /// screen of `--materials`. They stay loaded from then on.
    #[cfg(feature = "samples")]
    pub(crate) fn layer_materials(
        &mut self,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<[MaterialHandle; layers::SAMPLES], AppInitError> {
        let mut kept = std::mem::take(&mut self.layer_samples);
        let materials = self.materials(layers::MATERIALS, &mut kept, renderer, gpu, "material sample");
        self.layer_samples = kept;
        materials
    }

    /// Loads the materials `ids`, with the textures they name, until they are on `renderer`,
    /// keeping their handles in `kept`, and returns the renderer's handles in order. `what` names
    /// them in the error.
    #[cfg(feature = "samples")]
    fn materials<const N: usize>(
        &mut self,
        ids: [AssetId; N],
        kept: &mut Vec<Handle<Material>>,
        renderer: &mut Renderer,
        gpu: &GpuContext,
        what: &str,
    ) -> Result<[MaterialHandle; N], AppInitError> {
        // Asking again tries materials that failed before, as the character does.
        *kept = ids
            .iter()
            .map(|&id| self.server.load_with(id, LoadPriority::Critical))
            .collect::<Result<_, _>>()
            .map_err(AppInitError::msg)?;
        let mut loaded = Ok(());
        for handle in kept.iter() {
            let assets = &mut self.gpu;
            loaded = loaded.and(self.server.finish(handle, |upload| assets.upload(upload, renderer, gpu)));
        }
        for unloaded in self.server.take_unloaded() {
            self.gpu.unload(unloaded);
        }
        loaded.map_err(|error| AppInitError::msg(format!("the {what} materials didn't load: {error}")))?;
        Ok(ids.map(|id| self.gpu.materials.get(&id).expect("a ready material was uploaded here").object))
    }

    /// Loads until the face test head `layout` draws ([`FaceLayout::head`]) is on `renderer`,
    /// with its materials and the maps they name, and returns its mesh: the load screen of
    /// `--faces`. It stays loaded from then on.
    #[cfg(feature = "samples")]
    pub fn face_head(
        &mut self,
        layout: FaceLayout,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<MeshHandle, AppInitError> {
        let id = layout.head();
        // Asking again tries a head that failed before, as the character does.
        let head = self.server.load_with(id, LoadPriority::Critical).map_err(AppInitError::msg)?;
        let assets = &mut self.gpu;
        let loaded = self.server.finish(&head, |upload| assets.upload(upload, renderer, gpu));
        self.face_head = Some(head);
        for unloaded in self.server.take_unloaded() {
            self.gpu.unload(unloaded);
        }
        loaded.map_err(|error| AppInitError::msg(format!("the face head didn't load: {error}")))?;
        Ok(self.gpu.meshes.get(&id).expect("a ready mesh was uploaded here").object.handle)
    }

    /// Loads until the courtyard is on `renderer`, with its environment materials and the maps they
    /// name, and returns its mesh: the load screen of `--environment`. It stays loaded from then
    /// on.
    #[cfg(feature = "samples")]
    pub fn courtyard(
        &mut self,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<MeshHandle, AppInitError> {
        // Asking again tries a courtyard that failed before, as the character does.
        let courtyard = self
            .server
            .load_with(environment::COURTYARD, LoadPriority::Critical)
            .map_err(AppInitError::msg)?;
        let assets = &mut self.gpu;
        let loaded = self.server.finish(&courtyard, |upload| assets.upload(upload, renderer, gpu));
        self.courtyard = Some(courtyard);
        for unloaded in self.server.take_unloaded() {
            self.gpu.unload(unloaded);
        }
        loaded.map_err(|error| AppInitError::msg(format!("the courtyard didn't load: {error}")))?;
        Ok(self
            .gpu
            .meshes
            .get(&environment::COURTYARD)
            .expect("a ready mesh was uploaded here")
            .object
            .handle)
    }

    /// Loads until the fog cards are on `renderer`, the town's and the courtyard's, with their fog card
    /// materials and the map they read, and returns their meshes in [`environment::FOG_CARDS`] order. They
    /// stay loaded from then on.
    pub fn fog_cards(
        &mut self,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<[MeshHandle; environment::FOG_CARDS.len()], AppInitError> {
        // Asking again tries a card that failed before, as the character does. Every card is
        // asked for before the first is waited on, so their reads and decodes overlap, as the
        // foliage's do (review PA-009); the server still uploads each card's map and material
        // before its mesh.
        let cards = environment::FOG_CARDS
            .into_iter()
            .map(|id| self.server.load_with(id, LoadPriority::Critical).map_err(AppInitError::msg))
            .collect::<Result<Vec<_>, _>>()?;
        let assets = &mut self.gpu;
        let loaded: Result<(), _> = cards
            .iter()
            .try_for_each(|card| self.server.finish(card, |upload| assets.upload(upload, renderer, gpu)));
        self.fog_cards = cards;
        for unloaded in self.server.take_unloaded() {
            self.gpu.unload(unloaded);
        }
        loaded.map_err(|error| AppInitError::msg(format!("a fog card didn't load: {error}")))?;
        Ok(environment::FOG_CARDS
            .map(|id| self.gpu.meshes.get(&id).expect("a ready mesh was uploaded here").object.handle))
    }

    /// Loads until the foliage samples `view` draws are on `renderer`, with their foliage materials
    /// and the cards' maps, and returns their meshes: the load screen of `--foliage`. They stay
    /// loaded from then on. [`FoliageView::Proxies`] draws the tree cooked with levels and a canopy
    /// proxy (M6 G3) in the tree's place, and no other view loads it.
    #[cfg(feature = "samples")]
    pub fn foliage(
        &mut self,
        renderer: &mut Renderer,
        gpu: &GpuContext,
        view: FoliageView,
    ) -> Result<FoliageMeshes, AppInitError> {
        let tree = match view {
            FoliageView::Proxies => foliage::TREE_LEVELS,
            _ => foliage::TREE,
        };
        // Asking again tries plants that failed before, as the character does.
        let plants = [tree, foliage::BUSH, foliage::GRASS];
        let handles = plants
            .into_iter()
            .map(|id| self.server.load_with(id, LoadPriority::Critical).map_err(AppInitError::msg))
            .collect::<Result<Vec<_>, _>>()?;
        let assets = &mut self.gpu;
        let loaded: Result<(), _> = handles
            .iter()
            .try_for_each(|handle| self.server.finish(handle, |upload| assets.upload(upload, renderer, gpu)));
        self.foliage = handles;
        for unloaded in self.server.take_unloaded() {
            self.gpu.unload(unloaded);
        }
        loaded.map_err(|error| AppInitError::msg(format!("the foliage didn't load: {error}")))?;
        let mesh = |id| self.gpu.meshes.get(&id).expect("a ready mesh was uploaded here").object.handle;
        Ok(FoliageMeshes {
            tree: mesh(tree),
            bush: mesh(foliage::BUSH),
            grass: mesh(foliage::GRASS),
            in_field: false,
        })
    }

    /// Loads until the arcade and the courtyard's probe grid are on `renderer`, the arcade with
    /// its materials, and returns the arcade's mesh: the load screen of `--probes`. Both stay
    /// loaded from then on; the grid's key hours are [`Self::probe_hours`].
    #[cfg(feature = "samples")]
    pub fn probes(&mut self, renderer: &mut Renderer, gpu: &GpuContext) -> Result<MeshHandle, AppInitError> {
        // Asking again tries what failed before, as the character does.
        let arcade =
            self.server.load_with(environment::ARCADE, LoadPriority::Critical).map_err(AppInitError::msg)?;
        let grid =
            self.server.load_with(environment::PROBES, LoadPriority::Critical).map_err(AppInitError::msg)?;
        self.gpu.wanted_grid = Some(environment::PROBES);
        let assets = &mut self.gpu;
        let loaded = self
            .server
            .finish(&arcade, |upload| assets.upload(upload, renderer, gpu))
            .and_then(|()| self.server.finish(&grid, |upload| assets.upload(upload, renderer, gpu)));
        self.probes = Some((arcade, grid));
        for unloaded in self.server.take_unloaded() {
            self.gpu.unload(unloaded);
        }
        loaded
            .map_err(|error| AppInitError::msg(format!("the arcade and probe grid didn't load: {error}")))?;
        Ok(self.gpu.meshes.get(&environment::ARCADE).expect("a ready mesh was uploaded here").object.handle)
    }

    /// The water bodies on the renderer, by their surfaces' IDs, shown or not (M6 W3b).
    #[cfg(all(test, feature = "dev"))]
    pub(crate) fn water_on_renderer(&self) -> Vec<AssetId> {
        self.gpu.water.keys().copied().collect()
    }

    /// The hours of the time-of-day keys the uploaded probe grid was baked at, for time of day
    /// to pick the keys a frame blends (`TimeOfDay::probe_keys`); empty without a grid.
    pub fn probe_hours(&self) -> &[f32] {
        self.gpu.probe_grid.as_ref().map_or(&[], |(_, held)| &held.object)
    }

    /// The hours of the time-of-day keys the shown reflection probes were baked at (M5 L3), for time of day to
    /// pick the keys a frame composes them from, as [`Self::probe_hours`] are the grid's; empty with none shown.
    pub fn reflection_hours(&self) -> &[f32] {
        let shown = self.gpu.shown_reflections.and_then(|id| self.gpu.reflections.get(&id));
        shown.map_or(&[], |held| &held.object.1)
    }

    /// Loads until the hard-edged outline sample is on `renderer`, with the materials it embeds,
    /// and returns its mesh: the load screen of `--hard-edges`. It stays loaded from then on.
    #[cfg(feature = "samples")]
    pub fn hard_edges(
        &mut self,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<MeshHandle, AppInitError> {
        // Asking again tries a sample that failed before, as the character does.
        let mesh =
            self.server.load_with(outlines::HARD_EDGES, LoadPriority::Critical).map_err(AppInitError::msg)?;
        let assets = &mut self.gpu;
        let loaded = self.server.finish(&mesh, |upload| assets.upload(upload, renderer, gpu));
        self.hard_edges = Some(mesh);
        for unloaded in self.server.take_unloaded() {
            self.gpu.unload(unloaded);
        }
        loaded.map_err(|error| AppInitError::msg(format!("the hard-edged sample didn't load: {error}")))?;
        Ok(self.gpu.meshes.get(&outlines::HARD_EDGES).expect("a ready mesh was uploaded here").object.handle)
    }

    /// Mounts the pack of the zone whose source's stem is `stem`, and returns that zone, ready to read: a zone
    /// found by its name alone, so that no code names its ID. A pack holds one zone (`pack.rs`' grouping).
    ///
    /// A zone and its colliders need no uploader ([`AssetServer::finish_without_uploads`]), so uploads something
    /// else queued (a boot's, a restart's or a trip's) stay queued for the frame's: `finish` would hand them all
    /// to this call, which has no renderer (M4 H8).
    pub fn find_zone(&mut self, stem: &str) -> Result<Handle<Zone>, AppInitError> {
        let id = self.zone_id(stem)?;
        let zone = self.server.load_with(id, LoadPriority::Critical).map_err(AppInitError::msg)?;
        let stopwatch = Stopwatch::start();
        let remaining = || BATCH_WAIT.saturating_sub(stopwatch.elapsed());
        self.server
            .finish_without_uploads(&zone, &remaining)
            .map_err(|error| AppInitError::msg(format!("zone {stem} didn't load: {error}")))?;
        Ok(zone)
    }

    /// The ID of the zone whose source's stem is `stem`, its pack mounted.
    fn zone_id(&mut self, stem: &str) -> Result<AssetId, AppInitError> {
        let pack = sapphire_zone::pack_name(stem);
        if !self.server.is_mounted(&pack) {
            self.server.mount_now(&pack).map_err(AppInitError::msg)?;
        }
        let zones = self.server.assets_of_kind(&pack, AssetKind::Zone);
        let [id] = zones.as_slice() else {
            return Err(AppInitError::msg(format!("{pack} holds {} zones, not one", zones.len())));
        };
        Ok(*id)
    }

    /// Where a trip into the zone whose source's stem is `stem` goes, arriving at its spawner `at` (M6 W1b, the
    /// sandbox's `--trip-from`), as a zone's exit names it: the zone's ID, its pack, and the spawner's. Mounts its
    /// pack to find the zone, reading nothing of it, so the trip ([`scene::Scene::prefetch_zone`]) finds it mounted.
    pub fn zone_target(&mut self, stem: &str, at: &str) -> Result<scene::ZoneTarget, AppInitError> {
        let zone = self.zone_id(stem)?;
        let pack = sapphire_zone::pack_name(stem);
        Ok(scene::ZoneTarget { zone, pack, arrive: sapphire_core::Name::new(at).as_u64() })
    }

    /// What the zone whose source's stem is `stem` draws through as [`Self::open_zone`] opens it: its pack's keys,
    /// the ambient pass and the grid's constants if a probe grid comes with it, its wet surfaces if it may go
    /// wet (M5 L4), and its water and terrain if it draws them (M6 W3b, W13a). Its pack is mounted and its
    /// zone read, not uploaded, to say, so what else is loading waits for an uploader. For a boot that warms its
    /// first zone up off the frame before it stands it (M4 H2), so the open's prewarm finds everything built.
    pub fn zone_pipelines(&mut self, stem: &str) -> Result<PipelineInventory, AppInitError> {
        let id = self.zone_id(stem)?;
        let zone = self.server.load_with::<Zone>(id, LoadPriority::Critical).map_err(AppInitError::msg)?;
        let stopwatch = Stopwatch::start();
        let remaining = || BATCH_WAIT.saturating_sub(stopwatch.elapsed());
        let read = self.server.finish_cpu(&zone, &remaining);
        let read = read.map_err(|error| AppInitError::msg(format!("zone {stem} didn't load: {error}")))?;
        let pack = sapphire_zone::pack_name(stem);
        let air = self.zone_air(&read.view().presentation);
        let mut inventory = self.zone_draws(&pack, read.view(), air);
        if let Some(entry) = &self.left_out_of_zones {
            inventory.remove(entry);
        }
        Ok(inventory)
    }

    /// Declares the zone whose source's stem is `stem` with the packs from here on ([`Self::pipeline_inventory`]):
    /// the first zone a load opens, said before the renderer builds anything, so that what the packs' meshes draw
    /// through is built once, with the constants the zone decides (its fog volumes', its water's fog, its probe
    /// grid's, the storm deck's shadow), and its open builds nothing (M6 Z1c). Mounts its pack and reads the zone, as
    /// [`Self::zone_pipelines`]. A load that opens no zone declares none and warms its packs as they are.
    pub fn expect_zone(&mut self, stem: &str) -> Result<(), AppInitError> {
        self.zone_drawn = Some(self.zone_pipelines(stem)?);
        Ok(())
    }

    /// Says what a tool's weather, laid over every zone's from the load on, brings to the zone [`Self::expect_zone`]
    /// declares next and to every zone a load opens after it (M6 Z1c).
    pub fn expect_weather(&mut self, laid: LaidWeather) {
        self.laid_weather = laid;
    }

    /// How far a zone's weather reaches, of `presentation`, with what a tool's laid over it brings: its weather plan
    /// and day read once (M6 Y4), whether it may wet, fall and storm. The one place a zone's load and a declaration
    /// before it read it from, so that a renderer made anew (a lost device) under a tool's storm declares its deck.
    fn zone_air(&self, presentation: &ArchivedZonePresentation) -> scene::WeatherReach {
        let mut air = scene::weather_reach(presentation);
        air.storms |= self.laid_weather.storms;
        air.covers |= self.laid_weather.covers;
        air.wet |= self.laid_weather.wet;
        air
    }

    /// What `zone`, of pack `pack`, draws through as this content draws it, its weather reaching `air`: its pack's
    /// keys, and everything its presentation brings that a pipeline is built for or with. The one place a zone's
    /// load, a boot's warm-up before it and a trip's say it from (M6 Z1c), so that none leaves out a constant
    /// another brings, which would build every pipeline that takes it twice.
    pub(crate) fn zone_draws(
        &self,
        pack: &str,
        zone: &ArchivedZone,
        air: scene::WeatherReach,
    ) -> PipelineInventory {
        let presentation = &zone.presentation;
        // Lightning's bolt and the characters' breath are the world's effects, whose library is the stage's: a trip
        // warms them beside this and a load declares them by the stage's weather, by one rule
        // (`scene::EffectPipelines::zone_starts`, M6 Z3, line 51).
        let scene::WeatherReach { wet, falls, storms, optics, covers, strikes: _, chills: _ } = air;
        // Each water body's drawn surface, and how it draws (M6 W3b), and its sea (H1b).
        let water = if self.water { drawn_water(zone) } else { Vec::new() };
        let (water, ocean, ice) = water_pipelines(&water, self.sea_to_draw(zone));
        // Foliage reads grass's interaction buffer wherever a zone has plants (M6 W15b): its grass rules are in its
        // foliage document, which nothing before its load can read. So are what its plants shed (M6 N16): leaves and
        // petals are banded mesh particles, declared wherever it has plants and shedding is on, so a trip warms them
        // with the zone's own constants (a zone whose plants shed nothing builds the two families for nothing). Every
        // shed shipped is those alone (the pipeline's `what_the_forest_sheds_is_banded_mesh_particles_alone`, line
        // 51); once arrived the stage declares them by name, as a load does (`Scene::take_zone_sheds`).
        let foliage_field = presentation.foliage.is_some();
        let sheds = foliage_field && self.shedding;
        PipelineInventory {
            meshes: self.server.pipeline_keys_of(pack),
            probe_grid: self.probe_grids && presentation.probes.is_some(),
            reflection_probes: self.reflection_probes && presentation.reflections.is_some(),
            wet_surfaces: wet,
            cover_surfaces: covers,
            precipitation: self.precipitation && falls,
            storm_sky: self.storm_sky && storms,
            sky_optics: self.sky_optics && optics,
            beams: self.beams && !presentation.beams.is_empty(),
            froxels: self.lights_froxels(presentation.froxels.is_some()),
            water,
            ocean,
            ice,
            terrain: self.draws_terrain(presentation),
            fog_volumes: self.fog_volumes && !presentation.fog_volumes.is_empty(),
            foliage_field,
            footprints: self.footprints && scene::takes_prints(presentation),
            grass_trail: foliage_field,
            effect_meshes: sheds,
            effect_mesh_bands: sheds,
            ..PipelineInventory::default()
        }
    }

    /// Mounts zone `id`'s pack, builds what its meshes draw through, and loads until the zone is ready,
    /// with its probe grid, and everything near `focus`, in the zone's space, is on `renderer`: a zone's load
    /// screen. Returns the streamer that has it from there, whose cells then build nothing as they arrive. A
    /// capture pays for this too, as it would for the uploads that follow, which build what's unbuilt.
    pub fn open_zone<P>(
        &mut self,
        id: AssetId,
        pack: &str,
        focus: [f32; 3],
        settings: StreamSettings,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<Streamer<P>, AppInitError> {
        let zone = self.begin_zone(id, pack, renderer, gpu)?;
        Ok(self.preload_zone(zone, focus, settings, renderer, gpu))
    }

    /// Asks for what zone `zone` (found, [`Self::find_zone`]) is lit and backed by, its probe grid, its sky
    /// material and its reflection probes, without waiting for any of them: a stand's part before
    /// [`Self::begin_zone`]'s, so that their reads and decodes land while a boot screen draws between the two, and
    /// lighting the zone only mounts and uploads what has come (M5 X3: it waited about 11 ms on the frame's
    /// thread for them). What's asked is held loading until `begin_zone` takes it on, and let go if another zone
    /// is asked for. Nothing else changes: `begin_zone` asks for the same, and waits for what hasn't come.
    pub fn ask_for_zone_look(&mut self, zone: &Handle<Zone>) -> Result<(), AppInitError> {
        self.asked_look = Some(self.ask_look(zone)?);
        Ok(())
    }

    fn ask_look(&mut self, zone: &Handle<Zone>) -> Result<AskedLook, AppInitError> {
        let Some(read) = self.server.get(zone) else {
            return Err(AppInitError::msg(format!("zone {} isn't found yet", zone.id())));
        };
        let presentation = &read.presentation;
        let probes = presentation.probes.as_ref().copied().filter(|_| self.probe_grids);
        let sky = presentation.sky.as_ref().copied();
        let reflections = presentation.reflections.as_ref().copied().filter(|_| self.reflection_probes);
        let server = &mut self.server;
        let critical = LoadPriority::Critical;
        Ok(AskedLook {
            probes: probes.map(|id| server.load_with(id, critical)).transpose().map_err(AppInitError::msg)?,
            sky: sky.map(|id| server.load_with(id, critical)).transpose().map_err(AppInitError::msg)?,
            reflections: reflections
                .map(|id| server.load_with(id, critical))
                .transpose()
                .map_err(AppInitError::msg)?,
        })
    }

    /// [`Self::open_zone`]'s first half, which a boot stands on a frame of its own (M4 H4): the pack mounted and
    /// what its meshes draw through built, and the zone and its probe grid loaded and on `renderer`. What
    /// [`Self::ask_for_zone_look`] asked for it first is taken on as it is, waited for only if it hasn't come. A whole
    /// layout's world ([`Self::mount_zone_layout`]) is replaced only on success. Leaving that layout later never
    /// takes the new zone's terrain, water or field with it (M6 W14c's review).
    pub fn begin_zone(
        &mut self,
        id: AssetId,
        pack: &str,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<Handle<Zone>, AppInitError> {
        if !self.server.is_mounted(pack) {
            self.server.mount_now(pack).map_err(AppInitError::msg)?;
        }
        let zone: Handle<Zone> =
            self.server.load_with(id, LoadPriority::Critical).map_err(AppInitError::msg)?;
        let assets = &mut self.gpu;
        self.server
            .finish(&zone, |upload| assets.upload(upload, renderer, gpu))
            .map_err(|error| AppInitError::msg(format!("zone {id} didn't load: {error}")))?;
        let Some(read) = self.server.get(&zone) else {
            return Err(AppInitError::msg(format!("zone {id} isn't resident")));
        };
        let presentation = &read.presentation;
        let foliage = presentation.foliage.as_ref().map(|foliage| foliage.foliage);
        // Each water body's drawn surface, and how it draws (M6 W3b); its sea (M6 H1b), which the next update puts
        // on the renderer; and its water's shape, for the twin (M6 H1a).
        let water: Vec<DrawnWater> = if self.water { drawn_water(read) } else { Vec::new() };
        let sea = self.sea_to_draw(read);
        let twin = twin_water(read);
        let source = WaterSource::read(&zone, &self.server);
        let draws = self.zone_draws(pack, read, self.zone_air(presentation));
        let drawn = self.mount_zone_pack(pack, draws, renderer)?;
        let names = ZoneNames::read(&zone, pack, &self.server);
        let AskedLook { probes, sky, reflections } = self.ask_look(&zone)?;
        let water = ComingWater::ask(&mut self.server, (&water, sea), twin, LoadPriority::Critical)
            .map_err(AppInitError::msg)?;
        let failed = |what: &'static str| {
            move |error: LoadError| AppInitError::msg(format!("zone {id}'s {what} didn't load: {error}"))
        };
        let assets = &mut self.gpu;
        if let Some(grid) = &probes {
            self.server
                .finish(grid, |upload| assets.upload(upload, renderer, gpu))
                .map_err(failed("probe grid"))?;
        }
        if let Some(sky) = &sky {
            self.server
                .finish(sky, |upload| assets.upload(upload, renderer, gpu))
                .map_err(failed("sky material"))?;
        }
        if let Some(probes) = &reflections {
            self.server
                .finish(probes, |upload| assets.upload(upload, renderer, gpu))
                .map_err(failed("reflection probes"))?;
        }
        self.take_zone_ground(source, water, foliage, renderer, gpu)?;
        self.layout_zone = false;
        self.layout_sets.clear();
        self.zone_names = Some(names);
        self.zone_drawn = Some(drawn);
        self.select_zone_grid(probes);
        // A zone without reflection probes reflects its sky alone, whatever the last one had.
        self.gpu.want_reflections(reflections.as_ref().map(Handle::id));
        self.zone_sky = sky;
        self.zone_reflections = reflections;
        self.gpu.follow_wanted_grid(&self.server, self.zone_probes.as_ref(), renderer);
        self.gpu.follow_wanted_reflections(renderer);
        self.gpu.follow_water_looks(renderer);
        // What was asked for it is held by the zone's own handles now; another zone's goes.
        self.asked_look = None;
        Ok(zone)
    }

    /// Hold the current world while the replacement's water, terrain and foliage load. Both a zone's load
    /// and a whole layout use this path. Only the last step, after all required uploads, replaces the field.
    /// The source must describe the same revision as `water`: any intervening upload wait can
    /// publish a recook, which `follow_zone_water` must still see after this installation.
    fn take_zone_ground(
        &mut self,
        source: WaterSource,
        water: ComingWater,
        foliage: Option<AssetId>,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<(), AppInitError> {
        let zone = &source.zone;
        let id = zone.id();
        let failed = |what: &'static str| {
            move |error: LoadError| AppInitError::msg(format!("zone {id}'s {what} didn't load: {error}"))
        };
        let terrain = (self.ground == ZoneGround::Terrain)
            .then(|| ZoneTerrain::ask(&mut self.server, zone, LoadPriority::Critical))
            .transpose()
            .map_err(|error| AppInitError::msg(format!("zone {id}: {error}")))?
            .flatten();
        let foliage = foliage
            .map(|id| self.server.load_with::<Foliage>(id, LoadPriority::Critical))
            .transpose()
            .map_err(AppInitError::msg)?;
        let assets = &mut self.gpu;
        for material in &water.materials {
            self.server
                .finish(material, |upload| assets.upload(upload, renderer, gpu))
                .map_err(failed("water material"))?;
        }
        for mesh in &water.meshes {
            self.server
                .finish(mesh, |upload| assets.upload(upload, renderer, gpu))
                .map_err(failed("water surface"))?;
        }
        if let Some(terrain) = &terrain {
            let (layers, tiles) = terrain.handles();
            self.server
                .finish(layers, |upload| assets.upload(upload, renderer, gpu))
                .map_err(failed("terrain's layers"))?;
            for tile in tiles {
                self.server
                    .finish(tile, |upload| assets.upload(upload, renderer, gpu))
                    .map_err(failed("terrain"))?;
            }
        }
        self.take_zone_foliage(id, foliage, renderer, gpu)?;
        self.install_water(water);
        self.water_source = Some(source);
        self.zone_terrain = terrain;
        self.ground_again = None;
        self.stand_ins_moved = false;
        if let Some(terrain) = &mut self.zone_terrain {
            // Read before any cell is placed: no cell needs placing again for them.
            terrain.read_stand_ins(&self.server);
            terrain.take_stand_ins_moved();
        }
        self.follow_terrain(renderer);
        Ok(())
    }

    /// A pack from an older cook may contain an incompatible kind. Refuse the zone before
    /// arrival, while the previous zone's field is still intact.
    pub(crate) fn check_field_meshes(&self, meshes: &[Handle<Mesh>]) -> Result<(), String> {
        self.gpu.check_field_meshes(meshes)
    }

    /// Zone `id`'s foliage, `foliage`, in the foliage field (M6 G2b): its kinds, with their meshes and its trees'
    /// impostor atlases on `renderer` before it draws, which the field takes at the next update, every cell held
    /// before let go of. A zone's load and a layout of its pack's ([`Self::mount_zone_layout`], M6 W14c) both take
    /// it; the cells are the zone's streamer's, or the layout's.
    fn take_zone_foliage(
        &mut self,
        id: AssetId,
        foliage: Option<Handle<Foliage>>,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<(), AppInitError> {
        let failed = |what: &'static str| {
            move |error: LoadError| AppInitError::msg(format!("zone {id}'s {what} didn't load: {error}"))
        };
        if let Some(foliage) = &foliage {
            let assets = &mut self.gpu;
            self.server
                .finish(foliage, |upload| assets.upload(upload, renderer, gpu))
                .map_err(failed("foliage"))?;
        }
        // Its kinds' meshes, which the foliage names but doesn't depend on, on the renderer before it draws.
        let kind_meshes = foliage
            .as_ref()
            .and_then(|foliage| {
                crate::zone_field::ask_kind_meshes(&mut self.server, foliage, LoadPriority::Critical)
            })
            .transpose()
            .map_err(AppInitError::msg)?
            .unwrap_or_default();
        let atlases = foliage.as_ref().and_then(|foliage| {
            crate::zone_field::ask_atlases(&mut self.server, foliage, LoadPriority::Critical)
        });
        let meshes = kind_meshes.as_slice();
        let assets = &mut self.gpu;
        for mesh in meshes {
            self.server
                .finish(mesh, |upload| assets.upload(upload, renderer, gpu))
                .map_err(failed("foliage mesh"))?;
        }
        assets.check_field_meshes(meshes).map_err(AppInitError::msg)?;
        // Its trees' impostor atlases (M6 W16), on the renderer before the field draws. One that won't load is
        // warned of and leaves its kind drawing its coarsest level, as at the field's update: never the zone's
        // failure.
        for atlas in atlases.iter().flatten() {
            if let Err(error) = self.server.finish(atlas, |upload| assets.upload(upload, renderer, gpu)) {
                let error = error.to_string();
                tracing::warn!(target: LOG_TARGET, error, "an impostor atlas didn't load: its kind draws its coarsest level");
            }
        }
        self.zone_field.take(foliage, kind_meshes, atlases, None);
        self.zone_field.zone_on_stage = true;
        Ok(())
    }

    /// The zone a trip is bringing on stage (M5 M6), with its probe grid and its sky material, which came with it
    /// under its prefetch: the grid goes on the renderer at the next [`Self::update`], from the bytes the server
    /// kept of it, in place of the last zone's, or the last zone's comes off for a zone with none; and the sky
    /// draws with the zone's material, or the app's again ([`Self::zone_sky_material`]). What the last zone had
    /// goes with its handles, so a tier's renderer built from here on takes this zone's grid
    /// ([`Self::zone_probe_grid`]). And the renderer's mesh pool gives back the room the last zone's meshes held,
    /// from the next update on, under the trip's wipe ([`Self::meshes_given_back`], M5 D9).
    ///
    /// Its reflection probes, `reflections` (M5 L3), come with the arrival rather than its prefetch, so the
    /// renderer holds one zone's keys at a time (M6 E4): they're asked for here, shown under the wipe as they
    /// come, made over frames, and the wipe waits for them whole ([`Self::reflections_whole`]). The last zone's
    /// go now, from the server and then the renderer at the next update, though a pack that stays mounted (the
    /// arrived zone's way back) would have kept them cached; until the new ones are shown the zone reflects its
    /// sky, under the wipe. Its foliage's kinds, with their meshes the coming look held in, go in the foliage field
    /// at the same update, in place of the last zone's (M6 G2b).
    pub(crate) fn arrive_in_zone(
        &mut self,
        grid: Option<Handle<ProbeGrid>>,
        sky: Option<Handle<Material>>,
        reflections: Option<AssetId>,
        water: ComingWater,
        mut terrain: Option<ZoneTerrain>,
        (foliage, meshes, atlases, far): ComingFoliage,
    ) {
        if let Some(terrain) = &mut terrain {
            // Read before the arriving zone's cells are placed: none needs placing again for them.
            terrain.read_stand_ins(&self.server);
            terrain.take_stand_ins_moved();
        }
        self.zone_terrain = terrain;
        self.ground_again = None;
        self.stand_ins_moved = false;
        let reflections = reflections.and_then(|id| match self.server.load_with(id, LoadPriority::Critical) {
            Ok(reflections) => Some(reflections),
            Err(error) => {
                tracing::error!(target: LOG_TARGET, %error, "a zone's reflection probes can't be asked for");
                if let Some(names) = &mut self.zone_names {
                    names.absent = Some(self.server.pack_changes());
                }
                None
            }
        });
        self.zone_field.take(foliage, meshes, atlases, far);
        self.zone_field.zone_on_stage = true;
        self.select_zone_grid(grid);
        self.gpu.covered_show = true;
        self.zone_sky = sky;
        self.replace_reflections(reflections);
        // Its water bodies, uploaded unshown as they came, are shown at the next update with its looks; the last
        // zone's go with their handles, and the renderer frees them as the server lets them go (M6 W3b).
        self.install_water(water);
        self.gpu.give_back = GiveBack::Arrived;
    }

    /// Wants `reflections` shown in place of the zone on stage's, which go from the server now and from the renderer at
    /// the next update, though their pack stays mounted: it holds one zone's keys at a time (M6 E4).
    fn replace_reflections(&mut self, reflections: Option<Handle<ReflectionProbes>>) {
        self.gpu.want_reflections(reflections.as_ref().map(Handle::id));
        if let Some(left) = std::mem::replace(&mut self.zone_reflections, reflections) {
            let id = left.id();
            drop(left);
            if self.gpu.wanted_reflections != Some(id) {
                self.server.unload(id);
            }
        }
    }

    /// Publish a direct load's or a trip's water only once all required assets have arrived.
    fn install_water(&mut self, water: ComingWater) {
        let ComingWater { meshes, materials, looks, twin, sea } = water;
        self.zone_water = meshes;
        self.zone_twin = twin;
        self.zone_water_materials = materials;
        self.gpu.water_looks = looks;
        self.gpu.zone_sea = sea;
        self.gpu.water_changed = true;
    }

    /// Follows `zone`, of pack `pack`, which a trip is bringing on stage, as its cook changes: its water, and what it
    /// names of its look and ground.
    pub(crate) fn watch_zone(&mut self, zone: &Handle<Zone>, pack: &str) {
        self.water_source = Some(WaterSource::read(zone, &self.server));
        self.zone_names = Some(ZoneNames::read(zone, pack, &self.server));
    }

    /// Follows a recook of the zone on stage to what it names now: another probe grid, sky material, set of reflection
    /// probes, foliage or terrain, or none where it named one. Its cells, far trees and water follow it themselves, as
    /// does a new version of any of these under the same ID. Each takes the last one's place once it's in and what it
    /// draws through is built; one in no pack, or that doesn't load, leaves the last until a later pack brings it. The
    /// foliage alone goes at once, since the recooked zone's sets number the next one's kinds. Allocates nothing while
    /// nothing changed.
    fn follow_zone_names(&mut self, renderer: &mut Renderer) {
        let Some(mut names) = self.zone_names.take() else { return };
        let (version, packs) = (self.server.generation(&names.zone), self.server.pack_changes());
        if names.seen != version || names.absent.is_some_and(|at| at != packs) {
            self.ask_zone_names(&mut names, version);
        }
        self.take_zone_names(&mut names, renderer);
        self.zone_names = Some(names);
    }

    /// Reads what `names`' zone names at `version`, and asks for what isn't on stage.
    fn ask_zone_names(&mut self, names: &mut ZoneNames, version: u32) {
        let Some(zone) = self.server.get(&names.zone) else { return };
        let presentation = &zone.presentation;
        let probes = presentation.probes.as_ref().copied().filter(|_| self.probe_grids);
        let sky = presentation.sky.as_ref().copied();
        let reflections = presentation.reflections.as_ref().copied().filter(|_| self.reflection_probes);
        let foliage = presentation.foliage.as_ref().map(|foliage| foliage.foliage);
        let mut draws = self.zone_draws(&names.pack, zone, self.zone_air(presentation));
        if let Some(last) = &self.zone_drawn {
            // Its water changes apart ([`Self::follow_zone_water`]).
            (draws.water, draws.ocean, draws.ice) = (last.water, last.ocean, last.ice);
        }
        self.arrive_zone_draws(draws);
        (names.seen, names.warmed) = (version, None);
        // A walk's prints read the zone's own field and its surfaces' kinds.
        self.ground_again = Some(GroundBuild::default());
        let mut absent = false;
        names.probes = Renamed::ask(&mut self.server, self.zone_probes.as_ref(), probes, &mut absent);
        names.sky = Renamed::ask(&mut self.server, self.zone_sky.as_ref(), sky, &mut absent);
        names.reflections =
            Renamed::ask(&mut self.server, self.zone_reflections.as_ref(), reflections, &mut absent);
        let held = self.zone_field.foliage().map(|(foliage, _)| foliage.id());
        names.foliage = None;
        if held != foliage {
            names.foliage = foliage.and_then(|id| asked(&mut self.server, id, &mut absent));
            self.zone_field.replace_foliage(None);
        }
        let terrain = match self.ground {
            ZoneGround::Terrain => ZoneTerrain::ask(&mut self.server, &names.zone, LoadPriority::High),
            ZoneGround::Meshes => Ok(None),
        };
        names.terrain = match terrain {
            Ok(None) if self.zone_terrain.is_none() => None,
            Ok(Some(next)) if self.zone_terrain.as_ref().is_some_and(|last| last.same_as(&next)) => None,
            Ok(next) => Some(Renamed { next, failed: false }),
            Err(error) => {
                let zone = names.zone.id();
                tracing::warn!(target: LOG_TARGET, %zone, error, "a recooked zone keeps its last terrain");
                absent = true;
                None
            }
        };
        names.absent = absent.then(|| self.server.pack_changes());
    }

    /// Puts what `names`' zone names since its recook on stage, each once it's in.
    fn take_zone_names(&mut self, names: &mut ZoneNames, renderer: &mut Renderer) {
        let ZoneNames { probes, sky, reflections, foliage, terrain, warmed, .. } = names;
        let looks = probes.is_some() || sky.is_some() || reflections.is_some();
        if !looks && foliage.is_none() && terrain.is_none() {
            return;
        }
        let request = match (*warmed, &self.zone_drawn) {
            (Some(request), _) if renderer.owns_warm_up(request) => request,
            (_, Some(draws)) => *warmed.insert(renderer.warm(draws)),
            (_, None) => return,
        };
        if !renderer.is_warm(request) {
            return;
        }
        if let Some(foliage) = foliage.take() {
            self.zone_field.replace_foliage(Some(foliage));
        }
        let server = &self.server;
        let state = |handle: &Handle<ProbeGrid>| server.state(handle);
        if let Some(probes) = Renamed::take(probes, "probe grid", state) {
            self.select_zone_grid(probes);
        }
        let server = &self.server;
        if let Some(sky) = Renamed::take(sky, "sky material", |handle| server.state(handle)) {
            self.zone_sky = sky;
        }
        if let Some(reflections) =
            Renamed::take(reflections, "reflection probes", |handle| server.state(handle))
        {
            self.gpu.covered_show = false;
            self.replace_reflections(reflections);
        }
        let server = &self.server;
        if let Some(terrain) = Renamed::take(terrain, "terrain", |terrain| terrain.state(server)) {
            self.replace_terrain(terrain);
        }
    }

    /// Stands `terrain` in place of the zone on stage's, whose recook lays it otherwise, or none: what brushes pushed
    /// live stays on the cells both have, the meshes that stood in for the last ground, or stand in for this, are
    /// placed again, and its grass and footsteps' layers are made again.
    fn replace_terrain(&mut self, mut terrain: Option<ZoneTerrain>) {
        let last = self.zone_terrain.take();
        if let Some(terrain) = &mut terrain {
            terrain.read_stand_ins(&self.server);
            terrain.take_stand_ins_moved();
        }
        let undrawn = |terrain: &Option<ZoneTerrain>| {
            terrain.as_ref().map_or_else(Vec::new, |terrain| terrain.stand_ins().to_vec())
        };
        self.stand_ins_moved |= undrawn(&terrain) != undrawn(&last);
        #[cfg(any(feature = "dev", feature = "tools"))]
        if let (Some(terrain), Some(last)) = (&mut terrain, last) {
            terrain.take_live(last);
        }
        self.zone_terrain = terrain;
        self.terrain_changed();
    }

    /// The zone on stage's terrain has a later version, or gave way to another: its grass is made again on it, and the
    /// layers its footsteps read.
    fn terrain_changed(&mut self) {
        #[cfg(any(feature = "dev", feature = "tools"))]
        if let Some(terrain) = &self.zone_terrain {
            self.zone_field.terrain_pushed(terrain.pushed().clone(), &[]);
        }
        self.zone_field.terrain_reloaded();
        self.ground_again = Some(GroundBuild::default());
    }

    /// The layers footsteps read on the zone on stage's terrain, once they're built again from a later version of it:
    /// `None` while there are none new, and none inside it for a zone that names no layer's kind now.
    pub(crate) fn take_ground_again(&mut self) -> Option<Option<Arc<sapphire_zone::GroundLayers>>> {
        let build = self.ground_again.as_mut()?;
        if self.zone_terrain.as_ref().is_some_and(|terrain| !build.follow(terrain, &self.server)) {
            return None;
        }
        self.ground_again.take().map(|mut built| built.take())
    }

    pub(crate) fn water_volumes(&self) -> &[CookedWaterVolume] {
        self.water_source.as_ref().map_or(&[], |source| source.volumes.as_slice())
    }

    /// A live fight keeps the collision volumes it entered with. A presentation-only edit can still land.
    #[cfg(feature = "dev")]
    pub fn pin_water(&mut self, zone: Option<AssetId>) {
        if let Some(source) = &mut self.water_source {
            let pinned = zone == Some(source.zone.id());
            if source.pinned && !pinned && source.blocked {
                source.seen = None;
            }
            source.pinned = pinned;
        }
    }

    /// A layout or a load can finish while an older generation is still readable. Follow the eventual
    /// publication here, before publishing the draw list and the twin's stamp together.
    fn follow_zone_water(&mut self, renderer: &mut Renderer) {
        if let Some(source) = &mut self.water_source {
            if self.server.is_reloading(&source.zone) {
                return;
            }
            let version = self.server.generation(&source.zone);
            if source.absent.is_some_and(|id| self.server.contains(id)) {
                source.seen = None;
            }
            if source.seen != Some(version) {
                let Some(zone) = self.server.get(&source.zone) else { return };
                let volumes = WaterSource::volumes(zone);
                source.seen = Some(version);
                (source.pending, source.absent) = (None, None);
                source.blocked = true;
                if source.pinned && volumes != source.volumes {
                    tracing::warn!(target: LOG_TARGET, zone = %source.zone.id(), "water physics changed, restart the fight to take the new water");
                    return;
                }
                let water = if self.water { drawn_water(zone) } else { Vec::new() };
                let sea = zone_sea(zone).filter(|_| self.water).zip(self.sea_draw);
                let twin = twin_water(zone);
                let (water_pass, ocean, ice) = water_pipelines(&water, sea);
                let inventory = PipelineInventory { water: water_pass, ocean, ice, ..Default::default() };
                match ComingWater::ask(&mut self.server, (&water, sea), twin, LoadPriority::High) {
                    Ok(next) => {
                        source.pending =
                            Some(WaterChange { next, volumes, inventory, request: None, failed: false })
                    }
                    Err(error) => {
                        tracing::error!(target: LOG_TARGET, %error, "keeping the previous zone water");
                        let bodies = water.iter().flat_map(|body| [Some(body.mesh), body.look.material]);
                        let sea = sea.iter().flat_map(|(sea, _)| [sea.material, sea.coast]);
                        source.absent = bodies.chain(sea).flatten().find(|&id| !self.server.contains(id));
                    }
                }
            }
            if let Some(change) = &mut source.pending {
                let request = match change.request {
                    Some(request) if renderer.owns_warm_up(request) => request,
                    _ => *change.request.insert(renderer.warm(&change.inventory)),
                };
                if change.next.meshes.iter().any(|mesh| self.server.is_reloading(mesh))
                    || change.next.materials.iter().any(|material| self.server.is_reloading(material))
                {
                    return;
                }
                match change.next.follow(&self.server) {
                    Err(error) => {
                        if !std::mem::replace(&mut change.failed, true) {
                            tracing::error!(target: LOG_TARGET, %error, "keeping the previous zone water");
                        }
                        return;
                    }
                    Ok(true) if renderer.is_warm(request) => {
                        let change = source.pending.take().expect("the replacement just finished");
                        if let Some(draws) = &mut self.zone_drawn {
                            draws.water = change.inventory.water;
                            draws.ocean = change.inventory.ocean;
                            draws.ice = change.inventory.ice;
                        }
                        source.blocked = false;
                        source.volumes = change.volumes;
                        self.install_water(change.next);
                    }
                    Ok(_) => {
                        change.failed = false;
                        return;
                    }
                }
            }
            if self.water_source.as_ref().is_some_and(|source| source.blocked) {
                return;
            }
        }
        for (_, old) in self.gpu.previous_water.drain() {
            renderer.free_water(old);
        }
    }

    /// Lays a frame of a brush's strokes on the zone on stage's terrain (M6 W14b: a terrain push on the live link,
    /// which only a `dev` build has): on the tiles as the pushes left them, which the stage holds and lays again over
    /// each re-give of the cook's until a cook equal to them lands; the renderer writes each edited tile alone from
    /// the next frame on. All or none. Returns each edited cell's ground for the collision world
    /// ([`sapphire_gameplay::Simulation::edit_terrain`]). The zone's grass ring places again the chunks the push
    /// changed, on its heights and cover (M6 W14c); footsteps' layers and the zone walk's prints follow it through
    /// [`crate::scene::Scene::follow_terrain_push`].
    #[cfg(feature = "dev")]
    pub fn edit_terrain(
        &mut self,
        edit: &sapphire_livelink::protocol::TerrainEdit,
        renderer: &mut Renderer,
    ) -> Result<Vec<sapphire_gameplay::TerrainCellEdit>, String> {
        let terrain = self.zone_terrain.as_mut().ok_or("no zone with terrain is on stage")?;
        let cells = terrain.edit(edit, &self.server, renderer)?;
        let laid: Vec<[i32; 2]> = cells.iter().map(|cell| cell.cell).collect();
        self.zone_field.terrain_pushed(terrain.pushed().clone(), &laid);
        Ok(cells)
    }

    /// Lays `tiles` whole on the terrain a layout stood ([`crate::scene::Scene::lay_out_whole_zone`], M6 W14c: the
    /// editor's zone pane, each a cell's tile as its document holds it, its source file's bytes), as a terrain push
    /// lays a game's (`Self::edit_terrain`, a `dev` build's): the renderer writes each alone from the next frame on,
    /// each is laid again over a re-give of the cook's until a cook equal to it lands, and the grass ring places again
    /// the chunks they change, on their heights and cover. All or none: refused with no layout's terrain on stage,
    /// for a tile that doesn't read, or as the terrain refuses it (not on the renderer yet, another side, a cell it
    /// lacks).
    #[cfg(any(feature = "dev", feature = "tools"))]
    pub fn lay_layout_terrain(
        &mut self,
        tiles: &[([i32; 2], &[u8])],
        renderer: &mut Renderer,
    ) -> Result<(), String> {
        let terrain = self
            .zone_terrain
            .as_mut()
            .filter(|_| self.layout_zone)
            .ok_or("no layout's terrain is on stage")?;
        let files = tiles
            .iter()
            .map(|&([x, z], bytes)| {
                let file = sapphire_zone::terrain::TileFile::read(bytes)
                    .map_err(|error| format!("cell ({x}, {z})'s tile doesn't read: {error}"))?;
                Ok(([x, z], file))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let cells: Vec<[i32; 2]> = files.iter().map(|(cell, _)| *cell).collect();
        terrain.lay_tiles(files, renderer)?;
        self.zone_field.terrain_pushed(terrain.pushed().clone(), &cells);
        Ok(())
    }

    /// The cells brushes pushed live onto the zone on stage's terrain, as the last push left each (M6 W14c):
    /// `None` with no zone with terrain on stage.
    #[cfg(feature = "dev")]
    pub(crate) fn pushed_ground(&self) -> Option<&crate::terrain::PushedGround> {
        self.zone_terrain.as_ref().map(ZoneTerrain::pushed)
    }

    /// The grass chunks live terrain pushes marked to be placed again since the stage began, over every zone (R9, M6
    /// W14d): counted as a push lands, or, for a zone whose grass bed wasn't made yet, as it's made.
    #[cfg(feature = "dev")]
    pub fn grass_placed_again(&self) -> u32 {
        self.zone_field.grass_placed_again()
    }

    /// The zone on stage whose terrain brushes pushed live (M6 W14d), if they pushed any cell of it: what a fight
    /// started, restarted or entered there takes ([`Self::live_terrain_cells`]). `None` with no zone with terrain on
    /// stage, or none pushed. Allocates nothing.
    #[cfg(feature = "dev")]
    pub fn live_terrain_zone(&self) -> Option<AssetId> {
        let terrain = self.zone_terrain.as_ref()?;
        (!terrain.pushed().is_empty()).then(|| terrain.zone())
    }

    /// Each cell brushes pushed live onto the zone on stage's terrain, as the last push left it, as the collision
    /// world takes it (M6 W14d): the held tiles a fight that starts, restarts or enters the zone stands on, through
    /// `Combat::edit_terrain` and the scene's ground. Empty with nothing pushed.
    #[cfg(feature = "dev")]
    pub fn live_terrain_cells(&self) -> Vec<sapphire_gameplay::TerrainCellEdit> {
        self.zone_terrain.as_ref().map_or_else(Vec::new, |terrain| terrain.pushed().cell_edits())
    }

    /// Declares the arriving zone's `draws` ([`Self::zone_draws`]) in place of the last zone's
    /// ([`Self::pipeline_inventory`], M6 Z1c): what a renderer made from here on builds for it. Its trip warmed these
    /// and what the zone may start among the world's effects, which the stage declares itself once it has arrived,
    /// as after a load (`scene::EffectPipelines::zone_starts`, line 51).
    /// Leaves out what `--inventory-without` does, as the trip's warm-up did.
    pub(crate) fn arrive_zone_draws(&mut self, mut draws: PipelineInventory) {
        if let Some(entry) = &self.left_out_of_zones {
            draws.remove(entry);
        }
        self.zone_drawn = Some(draws);
    }

    /// Standalone close: let go of the whole look before unmounting its pack. The next update
    /// takes the grid, reflections and water off the renderer, as on arrival in a zone without them.
    pub(crate) fn leave_zone(&mut self) {
        self.zone_drawn = None;
        self.zone_probes = None;
        self.zone_sky = None;
        self.zone_reflections = None;
        self.gpu.wanted_grid = None;
        self.gpu.wanted_reflections = None;
        self.clear_zone_ground();
    }

    /// Gives the renderer the zone on stage's terrain once it's in, again for a new version or a new renderer, or
    /// takes the last zone's off (the `terrain` module).
    /// A later version of the terrain (a cooked pack landing as the game runs) makes the zone's grass again on it
    /// (M6 W14d), and the layers its footsteps read ([`Self::take_ground_again`]).
    fn follow_terrain(&mut self, renderer: &mut Renderer) {
        match &mut self.zone_terrain {
            Some(terrain) => {
                if terrain.follow(&mut self.server, renderer) {
                    self.terrain_changed();
                }
            }
            None if renderer.has_terrain() => {
                if let Err(error) = renderer.set_terrain(None) {
                    tracing::error!(target: LOG_TARGET, %error, "taking a zone's terrain off the renderer failed");
                }
            }
            None => {}
        }
    }

    /// Whether the zone on stage's reflection probes are whole on the renderer (M6 E4): shown, and every probe
    /// composed since, or none are wanted, or they can't come (their load failed, or the renderer refused them). A
    /// trip's arrival holds its wipe until they are ([`crate::scene::Scene::zone_arrived`]), so it never opens on a
    /// set half made.
    #[must_use]
    pub fn reflections_whole(&self) -> bool {
        let Some(wanted) = self.gpu.wanted_reflections else { return true };
        let failed = self
            .zone_reflections
            .as_ref()
            .is_some_and(|reflections| matches!(self.server.state(reflections), LoadState::Failed(_)));
        failed
            || self.gpu.reflections_refused()
            || (self.gpu.shown_reflections == Some(wanted) && self.gpu.reflections_whole)
    }

    /// Takes the reflection probes shown from `renderer` under the content, so it's refused as it shows them again.
    #[cfg(all(test, feature = "dev"))]
    pub(crate) fn lose_shown_reflections(&mut self, renderer: &mut Renderer) {
        let shown = self.gpu.shown_reflections.take().and_then(|id| self.gpu.reflections.get(&id));
        renderer.free_reflection_probes(shown.expect("a set is shown").object.0);
    }

    /// Hides the reflection probes shown as a `renderer` short of memory leaves them, refused though they're whole.
    #[cfg(all(test, feature = "dev"))]
    pub(crate) fn refuse_shown_reflections(&mut self, renderer: &mut Renderer) {
        let shown = self.gpu.shown_reflections.take().and_then(|id| self.gpu.reflections.get(&id));
        self.gpu.refused_reflections = shown.map(|held| (held.slot, held.generation));
        renderer.set_reflection_probes(None).expect("hidden");
    }

    /// The zone on stage's sky material on the renderer, once it's there: what the sky draws with in place of the
    /// app's. `None` for a zone that names none.
    #[must_use]
    pub fn zone_sky_material(&self) -> Option<MaterialHandle> {
        let sky = self.zone_sky.as_ref()?;
        self.gpu.materials.get(&sky.id()).map(|held| held.object)
    }

    /// [`Self::open_zone`]'s second half, after [`Self::begin_zone`]: everything near `focus`, in the zone's
    /// space, loaded and on `renderer`, and the streamer that has it from there.
    pub fn preload_zone<P>(
        &mut self,
        zone: Handle<Zone>,
        focus: [f32; 3],
        settings: StreamSettings,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Streamer<P> {
        let mut streamer = Streamer::new(zone, self.paced(settings));
        let assets = &mut self.gpu;
        streamer.preload(focus, &mut self.server, |upload| assets.upload(upload, renderer, gpu));
        streamer
    }

    /// Warms up what a zone that may come next draws through, `draws` ([`Self::zone_draws`]), off the frame (M4 H1,
    /// `Renderer::warm`): the zone of pack `pack`, whose first mesh mustn't be asked for until
    /// [`Self::prewarms_pack`] says it's done, so that no upload finds one unbuilt. No frame in a hub builds any of it
    /// or waits for it. All at once, its zone read, rather than its pack's keys first and its look's after (M6 Z1c),
    /// which built the pack's again with the look's constants.
    pub(crate) fn queue_zone_prewarm(&mut self, pack: &str, mut draws: PipelineInventory) {
        if let Some(entry) = &self.left_out_of_zones {
            draws.remove(entry);
        }
        self.zone_prewarms.push(OffFrameWarm {
            pack: Some(pack.to_owned()),
            inventory: draws,
            request: None,
        });
    }

    /// Whether what [`Self::queue_zone_prewarm`] asked for has yet to be built.
    pub(crate) fn prewarms_pack(&self, pack: &str) -> bool {
        self.zone_prewarms.iter().any(|prewarm| prewarm.pack.as_deref() == Some(pack))
    }

    /// Lets go of what [`Self::queue_zone_prewarm`] asked for.
    pub(crate) fn drop_zone_prewarm(&mut self, pack: &str) {
        self.zone_prewarms.retain(|prewarm| prewarm.pack.as_deref() != Some(pack));
    }

    /// Warms `inventory` up off the frame from the next [`Self::update`] on, as a zone coming next warms
    /// ([`Self::queue_zone_prewarm`]), asking again of a renderer made since (M4 C7): what a load leaves for after
    /// its screen, so the screen doesn't wait for it. Whatever draws through it must wait until
    /// [`Self::warms_after_load`] says it's built, or build it on its frame, as a first use.
    pub fn warm_after_load(&mut self, inventory: PipelineInventory) {
        self.zone_prewarms.push(OffFrameWarm { pack: None, inventory, request: None });
    }

    /// Whether anything [`Self::warm_after_load`] asked for has yet to be built and taken in, as of the last
    /// [`Self::update`].
    #[must_use]
    pub fn warms_after_load(&self) -> bool {
        self.zone_prewarms.iter().any(|prewarm| prewarm.pack.is_none())
    }

    /// What this frame's update took to ask for the pipelines of zones coming next (M3 Z1): since M4 H1 they
    /// build off the frame, so only the asking.
    #[must_use]
    pub fn zone_prewarm_time(&self) -> std::time::Duration {
        self.zone_prewarm_time
    }

    fn prewarm_next_zones(&mut self, renderer: &mut Renderer) {
        let stopwatch = Stopwatch::start();
        self.zone_prewarms.retain_mut(|prewarm| {
            // Asked once, and again of a renderer made since.
            let request = match prewarm.request {
                Some(request) if renderer.owns_warm_up(request) => request,
                _ => *prewarm.request.insert(renderer.warm(&prewarm.inventory)),
            };
            !renderer.is_warm(request)
        });
        self.warm_up = renderer.warm_up();
        self.zone_prewarm_time = stopwatch.elapsed();
    }

    /// How far the renderer's warm-up had got at the last [`Self::update`]: what a wipe held for a zone's
    /// pipelines shows (M4 H2).
    #[must_use]
    pub fn warm_up(&self) -> WarmUpProgress {
        self.warm_up
    }

    /// The cooked bytes of asset `id`, while the server holds them.
    #[must_use]
    pub fn cooked_bytes(&self, id: AssetId) -> Option<&[u8]> {
        self.server.cooked_bytes(id)
    }

    /// Lets go of what a layout put on the stage ([`Self::mount_zone_layout`], M6 H7, W14c): its water's bodies, their
    /// materials, looks and twin, and its sea, its terrain, which the next update takes off the renderer, and its
    /// foliage, which the field lets go of at the next update. Nothing if what's on stage isn't a layout's: a zone's
    /// load and a trip keep theirs.
    pub(crate) fn leave_zone_layout(&mut self) {
        if !std::mem::take(&mut self.layout_zone) {
            return;
        }
        self.clear_zone_ground();
    }

    fn clear_zone_ground(&mut self) {
        self.layout_sets.clear();
        self.zone_water = Vec::new();
        self.zone_water_materials = Vec::new();
        self.zone_twin = Vec::new();
        self.water_source = None;
        self.zone_names = None;
        self.ground_again = None;
        self.stand_ins_moved = false;
        self.gpu.water_looks = HashMap::new();
        self.gpu.zone_sea = None;
        self.gpu.water_changed = true;
        self.zone_terrain = None;
        self.close_zone_field();
    }

    /// Mounts zone pack `pack` for a layout of its placements with its zone's world (M6 H7, W14c: the editor's zone
    /// view, [`crate::scene::Scene::lay_out_whole_zone`]): its zone loaded, its bodies and sea, its terrain and its
    /// foliage on `renderer` as a zone's load puts them, through the same pipelines and no others, and every cell's
    /// plants in the foliage field, since a layout has no streamer and its view takes in the whole zone; the grass
    /// ring follows the camera as a zone's does ([`Self::follow_zone_grass`]). Its other looks (sky, probes, weather)
    /// aren't a layout's. The zone's handle keeps it loaded; a pack with no zone mounts as [`Self::mount_zone_pack`]
    /// does.
    pub(crate) fn mount_zone_layout(
        &mut self,
        pack: &str,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<Option<Handle<Zone>>, AppInitError> {
        if !self.server.is_mounted(pack) {
            self.server.mount_now(pack).map_err(AppInitError::msg)?;
        }
        let Some(id) = self.server.assets_of_kind(pack, AssetKind::Zone).first().copied() else {
            self.mount_zone_pack(pack, PipelineInventory::default(), renderer)?;
            return Ok(None);
        };
        let zone: Handle<Zone> =
            self.server.load_with(id, LoadPriority::Critical).map_err(AppInitError::msg)?;
        let assets = &mut self.gpu;
        self.server
            .finish(&zone, |upload| assets.upload(upload, renderer, gpu))
            .map_err(|error| AppInitError::msg(format!("zone {id} didn't load: {error}")))?;
        let bodies: Vec<DrawnWater> =
            self.server.get(&zone).filter(|_| self.water).map_or_else(Vec::new, drawn_water);
        let sea = self.server.get(&zone).and_then(|zone| self.sea_to_draw(zone));
        let terrain = self.server.get(&zone).is_some_and(|zone| self.draws_terrain(&zone.presentation));
        let (foliage, cells) = self
            .server
            .get(&zone)
            .and_then(|zone| zone.presentation.foliage.as_ref())
            .map_or((None, Vec::new()), |foliage| {
                let cells = foliage
                    .cells
                    .iter()
                    .map(|cell| (cell.coord.map(|value| value.to_native()), cell.scatter));
                (Some(foliage.foliage), cells.collect())
            });
        let twin = self.server.get(&zone).map_or_else(Vec::new, twin_water);
        let source = WaterSource::read(&zone, &self.server);
        let (water, ocean, ice) = water_pipelines(&bodies, sea);
        let draws = PipelineInventory {
            water,
            ocean,
            ice,
            terrain,
            foliage_field: foliage.is_some(),
            // The field reads the trail wherever it has grass, as `zone_draws` declares it, or every foliage piece is
            // built again with the trail's constant once the field takes its kinds.
            grass_trail: foliage.is_some(),
            ..PipelineInventory::default()
        };
        self.mount_zone_pack(pack, draws, renderer)?;
        let water = ComingWater::ask(&mut self.server, (&bodies, sea), twin, LoadPriority::Critical)
            .map_err(AppInitError::msg)?;
        // Every cell's plants, held until the next layout's are, so a set in both needn't load again.
        let stopwatch = Stopwatch::start();
        let remaining = || BATCH_WAIT.saturating_sub(stopwatch.elapsed());
        let sets = cells
            .iter()
            .map(|(_, id)| self.server.load_with::<ScatterSet>(*id, LoadPriority::Critical))
            .collect::<Result<Vec<_>, _>>()
            .map_err(AppInitError::msg)?;
        for set in &sets {
            let assets = &mut self.gpu;
            self.server
                .finish_with_budget(set, &remaining, |upload| assets.upload(upload, renderer, gpu))
                .map_err(|error| AppInitError::msg(format!("zone {id}'s plants didn't load: {error}")))?;
        }
        self.take_zone_ground(source, water, foliage, renderer, gpu)?;
        self.layout_zone = true;
        self.zone_names = None;
        // A still view's grass is placed whole at once, as a capture's settles.
        self.zone_field.grass_chunks = u32::MAX;
        for ((coord, _), set) in cells.into_iter().zip(&sets) {
            if let Some(placed) = self.server.get(set) {
                self.zone_field.cells.place(coord, placed, [0.0; 3]);
            }
        }
        self.layout_sets = sets;
        Ok(Some(zone))
    }

    /// Mounts zone pack `pack` if it isn't, and builds what every mesh in it and what `draws` lists beside them
    /// draws through on `renderer`. Returns all it listed.
    pub(crate) fn mount_zone_pack(
        &mut self,
        pack: &str,
        mut draws: PipelineInventory,
        renderer: &mut Renderer,
    ) -> Result<PipelineInventory, AppInitError> {
        if !self.server.is_mounted(pack) {
            self.server.mount_now(pack).map_err(AppInitError::msg)?;
        }
        draws.meshes.extend(self.server.pipeline_keys_of(pack));
        if let Some(entry) = &self.left_out_of_zones {
            draws.remove(entry);
        }
        let built = renderer.prewarm(&draws);
        tracing::info!(target: LOG_TARGET, pack, keys = draws.meshes.len(), built, "a zone's pipelines prewarmed");
        Ok(draws)
    }

    /// Brings what `streamer` holds to `renderer`, a new one.
    pub(crate) fn finish_zone_meshes<P>(
        &mut self,
        streamer: &mut Streamer<P>,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) {
        let assets = &mut self.gpu;
        if let Some(grid) = &self.zone_probes
            && let Err(error) = self.server.finish(grid, |upload| assets.upload(upload, renderer, gpu))
        {
            tracing::warn!(target: LOG_TARGET, %error, "a zone's probe grid didn't reach the new renderer");
        }
        if let Some(probes) = &self.zone_reflections
            && let Err(error) = self.server.finish(probes, |upload| assets.upload(upload, renderer, gpu))
        {
            tracing::warn!(target: LOG_TARGET, %error, "a zone's reflection probes didn't reach the new renderer");
        }
        streamer.finish_held(&mut self.server, |upload| assets.upload(upload, renderer, gpu));
    }

    /// What a zone's streaming reads: the server its meshes load through, and each mesh's handle on the
    /// renderer, if it's there.
    pub(crate) fn streaming_parts(
        &mut self,
    ) -> (&mut AssetServer, impl Fn(AssetId) -> Option<MeshHandle> + use<'_>) {
        let meshes = &self.gpu.meshes;
        (&mut self.server, move |id| meshes.get(&id).map(|held| held.object.handle))
    }

    /// Whether the meshes the zone places undrawn moved since the last call: its terrain refused, or a version taken
    /// after one was (M6 W13a), or another terrain or none in its place since a recook. The stage places the zone's
    /// cells again if so.
    pub(crate) fn take_zone_stand_ins_moved(&mut self) -> bool {
        let replaced = std::mem::take(&mut self.stand_ins_moved);
        self.zone_terrain.as_mut().is_some_and(ZoneTerrain::take_stand_ins_moved) || replaced
    }

    /// [`Self::streaming_parts`] with the meshes a zone places undrawn, sorted: the stand-ins its terrain's tiles
    /// name, while it has terrain ([`ZoneGround::Terrain`]); none under [`ZoneGround::Meshes`], which asks for none.
    /// And the zone on stage's plants on their way to the foliage field (M6 G2b), which its streamer's cells place.
    pub(crate) fn zone_streaming_parts(
        &mut self,
    ) -> (&mut AssetServer, impl Fn(AssetId) -> Option<MeshHandle> + use<'_>, &[AssetId], &mut ZoneField)
    {
        let meshes = &self.gpu.meshes;
        let undrawn = self.zone_terrain.as_ref().map_or(&[][..], ZoneTerrain::stand_ins);
        let find = move |id| meshes.get(&id).map(|held| held.object.handle);
        (&mut self.server, find, undrawn, &mut self.zone_field)
    }

    /// Follows the eye at `eye`, in `zone`'s space (`[x, z]`), with the zone on stage's grass ring (M6 W15a), the
    /// zone's space `offset` from the world's: its chunks started on the jobs pool go in the field at a later
    /// update, the next if [`Self::set_grass_waits`]. And its far trees (M6 W16c), asked for once and held in the
    /// field's cells once they're in.
    pub(crate) fn follow_zone_grass(&mut self, zone: &Handle<Zone>, eye: [f32; 2], offset: [f32; 3]) {
        let tiles = self.zone_terrain.as_ref().map_or(&[][..], |terrain| terrain.handles().1);
        self.zone_field.follow_grass(&self.server, zone, tiles, eye, offset);
        self.zone_field.follow_far(&mut self.server, zone, offset);
    }

    /// Whether each update waits for the zone's grass chunks still on the jobs pool (M6 W15a): `true` where what's
    /// drawn is owed to be the same whatever the pool's timing (a capture, a counted or timed walk), `false` (the
    /// default, a game's) to take what's done and leave the rest for a later frame, since the pool is shared with
    /// decodes and shader builds. A settle's update waits for the chunks whatever this says, but its follow waits
    /// for the zone's grass bed only where this does: a settle ends the same either way, since it runs until
    /// everything is in, only in more passes.
    pub fn set_grass_waits(&mut self, waits: bool) {
        self.zone_field.set_grass_waits(waits);
    }

    /// See [`Self::set_grass_waits`].
    pub fn grass_waits(&self) -> bool {
        self.zone_field.grass_waits()
    }

    /// Whether the stage may lay a cover ([`Scene::may_cover`](crate::Scene::may_cover)) from the next update on:
    /// deep snow's press has textures and draws only while it may (M6 V8a, [`Renderer::declare_cover`]). The
    /// scene says so every frame and as a zone opens or arrives, before the update that starts the interaction
    /// buffer over for it.
    pub(crate) fn set_zone_covers(&mut self, covers: bool) {
        self.zone_field.set_covers(covers);
    }

    /// Lets go of the zone on stage's foliage: the field is cleared at the next update (M6 G2b).
    pub(crate) fn close_zone_field(&mut self) {
        self.zone_field.take(None, Vec::new(), None, None);
        self.zone_field.zone_on_stage = false;
    }

    /// Draws the plants of `cells` in the foliage field as an editor's still view shows them (M6 G2c, G7's 3D
    /// preview): `foliage`'s kinds, from a mounted pack, with their meshes on `renderer` before this returns,
    /// and each cell's set in the zone's own space, as
    /// [`Scene::lay_out_zone`](crate::scene::Scene::lay_out_zone) lays a zone out at the world's origin, with its
    /// grass (M6 G8): the cell's clumps as `sapphire_zone::foliage::place_grass_chunk` places them, the zone's ring's
    /// own placement, handed to the field chunk by chunk as the ring hands them, so the grass fades and draws as a
    /// zone's does;
    /// every cell held before goes. The kinds and the cells go into the field at the next [`Self::update`],
    /// every grass chunk at once, as a capture settles; again with the same `foliage` takes the kinds again,
    /// a new cook's. Only a stage with no zone on it previews, since its field is the zone's.
    ///
    /// # Errors
    ///
    /// When a zone is on stage, whose streamer the field is; when the foliage or one of its kinds' meshes
    /// isn't in a mounted pack or doesn't load.
    pub fn preview_zone_field(
        &mut self,
        foliage: AssetId,
        cells: &[([i32; 2], &sapphire_zone::ArchivedScatterSet, &[sapphire_zone::foliage::Placed])],
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<(), AppInitError> {
        if self.zone_field.zone_on_stage {
            return Err(AppInitError::msg(
                "a zone is on stage: its field is its streamer's, not a preview's",
            ));
        }
        let assets = &mut self.gpu;
        let handle: Handle<Foliage> =
            self.server.load_with(foliage, LoadPriority::Critical).map_err(AppInitError::msg)?;
        self.server
            .finish(&handle, |upload| assets.upload(upload, renderer, gpu))
            .map_err(|error| AppInitError::msg(format!("a preview's foliage: {error}")))?;
        self.zone_field.take(Some(handle), Vec::new(), None, None);
        let meshes = self
            .zone_field
            .ask_meshes(&mut self.server, LoadPriority::Critical)
            .map_err(AppInitError::msg)?;
        for mesh in meshes {
            self.server
                .finish(mesh, |upload| assets.upload(upload, renderer, gpu))
                .map_err(|error| AppInitError::msg(format!("a preview's foliage mesh: {error}")))?;
        }
        assets.check_field_meshes(meshes).map_err(AppInitError::msg)?;
        // Its trees' impostor atlases (M6 W16), as a zone's load asks for them: one that won't load is warned of
        // and leaves its kind drawing its coarsest level.
        let atlases = self.zone_field.ask_atlases(&mut self.server, LoadPriority::Critical);
        let assets = &mut self.gpu;
        for atlas in atlases {
            if let Err(error) = self.server.finish(atlas, |upload| assets.upload(upload, renderer, gpu)) {
                let error = error.to_string();
                tracing::warn!(target: LOG_TARGET, error, "an impostor atlas didn't load: its kind draws its coarsest level");
            }
        }
        // With grass's read of its interaction buffer, as a zone's load declares it, or the kinds going in would
        // build the field's pipelines again.
        renderer.prewarm(&PipelineInventory {
            foliage_field: true,
            grass_trail: true,
            ..PipelineInventory::default()
        });
        for &(coord, set, grass) in cells {
            self.zone_field.cells.place(coord, set, [0.0; 3]);
            let mut chunks: std::collections::BTreeMap<[i32; 2], Vec<_>> = std::collections::BTreeMap::new();
            for clump in grass {
                let chunk = sapphire_zone::foliage::chunk_of(clump.instance.position);
                chunks.entry(chunk).or_default().push((clump.kind, clump.instance));
            }
            for (chunk, clumps) in chunks {
                self.zone_field.cells.place_grass(coord, chunk, &clumps);
            }
        }
        self.zone_field.grass_chunks = u32::MAX;
        Ok(())
    }

    /// Brings the zone on stage's foliage to `renderer`, a new one, whose field takes its kinds and every cell
    /// again at the next update (M6 G2b).
    pub(crate) fn finish_zone_field(&mut self, renderer: &mut Renderer, gpu: &GpuContext) {
        let assets = &mut self.gpu;
        if let Some((foliage, meshes)) = self.zone_field.foliage() {
            let finished =
                std::iter::once(self.server.finish(foliage, |upload| assets.upload(upload, renderer, gpu)))
                    .chain(
                        meshes.iter().map(|mesh| {
                            self.server.finish(mesh, |upload| assets.upload(upload, renderer, gpu))
                        }),
                    );
            for error in finished.filter_map(Result::err) {
                tracing::warn!(target: LOG_TARGET, %error, "a zone's foliage didn't reach the new renderer");
            }
        }
        // Its impostor atlases too (M6 W16), so the field's kinds are set at the next update rather than after the
        // re-upload's queue; one that fails leaves its kind drawing its coarsest level.
        for atlas in self.zone_field.atlases() {
            if let Err(error) = self.server.finish(atlas, |upload| assets.upload(upload, renderer, gpu)) {
                tracing::warn!(target: LOG_TARGET, %error, "an impostor atlas didn't reach the new renderer");
            }
        }
        self.zone_field.renderer_changed();
    }

    /// Whether the zone on stage's foliage has its kinds in the foliage field, or has none (M6 G2b).
    #[must_use]
    pub fn zone_field_kinds_in(&self) -> bool {
        self.zone_field.kinds_in()
    }

    /// Whether every cell the zone on stage placed is in the foliage field, its grass whole (M6 G2b).
    #[must_use]
    pub fn zone_field_settled(&self) -> bool {
        self.zone_field.settled()
    }

    /// The zone on stage's impostor atlases' textures, as asked for (M6 W16b's tests).
    #[cfg(all(test, feature = "dev"))]
    pub(crate) fn zone_field_atlases(&self) -> Vec<AssetId> {
        self.zone_field.atlases().iter().map(Handle::id).collect()
    }

    /// The zone field's prefetched atlas levels still held, and the bytes of the atlases it last gave the field
    /// (M6 W16b's tests).
    #[cfg(all(test, feature = "dev"))]
    pub(crate) fn zone_field_atlas_state(&self) -> (usize, u64) {
        (self.zone_field.atlas_levels_held(), self.zone_field.given_atlas_bytes())
    }

    /// What the zone on stage's cells held and handed the foliage field at the last update (M6 G2b, rule R9).
    #[must_use]
    pub fn zone_field_stats(&self) -> FieldCellStats {
        self.zone_field.stats()
    }

    /// A count that changes whenever the zone on stage's foliage kinds or cells do (M6 G5): what the scene's
    /// shedding is laid again by ([`Self::lay_shedding`]).
    pub(crate) fn zone_field_generation(&self) -> u64 {
        self.zone_field.cells.generation()
    }

    /// The effects the zone on stage's plants shed (M6 G5), by name ([`shed_effects`]): none without a foliage.
    pub(crate) fn zone_sheds(&self) -> impl Iterator<Item = &str> {
        let foliage = self.zone_field.foliage().map(|(foliage, _)| foliage);
        foliage.and_then(|foliage| shed_effects(&self.server, foliage)).into_iter().flatten()
    }

    /// Lays `shedding` from the zone on stage's foliage (M6 G5): its kinds, each with its canopy's and its mesh's
    /// boxes, and the trees of every cell held; nothing while its kinds aren't in the field. Allocates.
    pub(crate) fn lay_shedding(&self, shedding: &mut Shedding, effects: &WorldEffects) {
        let meshes = &self.gpu.meshes;
        let boxes = |id: AssetId| meshes.get(&id).map(|held| (held.object.bounds, held.object.canopy));
        match self.zone_field.shed_kinds(&self.server, boxes) {
            Some(kinds) => shedding.lay(&kinds, self.zone_field.cells.chunks(), effects),
            None => shedding.clear(),
        }
    }

    /// Loads until the look-dev town's plants and its mountains are on `renderer`, with their
    /// materials and the maps they name, and returns their meshes: the load screen of
    /// `--look-dev`. They stay loaded from then on. The town itself is a zone ([`Self::open_zone`]).
    pub fn town(&mut self, renderer: &mut Renderer, gpu: &GpuContext) -> Result<TownMeshes, AppInitError> {
        // Asking again tries a town that failed before, as the character does.
        let ids = Plant::ALL.map(Plant::id).into_iter().chain(lookdev::MOUNTAINS);
        let handles = ids
            .map(|id| self.server.load_with(id, LoadPriority::Critical).map_err(AppInitError::msg))
            .collect::<Result<Vec<_>, _>>()?;
        let assets = &mut self.gpu;
        let loaded: Result<(), _> = handles
            .iter()
            .try_for_each(|handle| self.server.finish(handle, |upload| assets.upload(upload, renderer, gpu)));
        self.town = handles;
        for unloaded in self.server.take_unloaded() {
            self.gpu.unload(unloaded);
        }
        loaded.map_err(|error| AppInitError::msg(format!("the look-dev town didn't load: {error}")))?;
        let mesh = |id| self.gpu.meshes.get(&id).expect("a ready mesh was uploaded here").object.handle;
        Ok(TownMeshes {
            plants: Plant::ALL.map(|plant| mesh(plant.id())),
            mountains: lookdev::MOUNTAINS.map(mesh),
        })
    }

    /// Mounts the pack `name` unless it is, waiting for its header: one only some apps read, as the
    /// fonts are, which a load straight after needs mounted.
    pub fn mount_pack(&mut self, name: &str) -> Result<(), AppInitError> {
        if !self.server.is_mounted(name) {
            self.server
                .mount_now(name)
                .map_err(|error| AppInitError::msg(format!("the pack {name}: {error}")))?;
        }
        Ok(())
    }

    /// Loads the asset `id` until it's resident and on `renderer`, with whatever it names, and returns its
    /// handle, which keeps it loaded for as long as it's held. Asking again tries what failed before, as the
    /// character does.
    pub fn hold<T: Asset>(
        &mut self,
        id: AssetId,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<Handle<T>, AppInitError> {
        let handle = self.server.load_with(id, LoadPriority::Critical).map_err(AppInitError::msg)?;
        let assets = &mut self.gpu;
        let loaded = self.server.finish(&handle, |upload| assets.upload(upload, renderer, gpu));
        for unloaded in self.server.take_unloaded() {
            self.gpu.unload(unloaded);
        }
        loaded.map_err(AppInitError::msg)?;
        Ok(handle)
    }

    /// Retains exact checked CPU bytes before the renderer uploads the asset.
    pub fn preload_cpu<T: Asset>(
        &mut self,
        id: AssetId,
        remaining: &impl Fn() -> std::time::Duration,
    ) -> Result<CpuResident<T>, LoadError> {
        let handle = self.server.load_with(id, LoadPriority::Critical)?;
        self.server.finish_cpu(&handle, remaining)
    }

    /// Loads the exact graph, skeleton and deduplicated clip bank used by a fixed owner.
    pub fn preload_body_graph(
        &mut self,
        graph_id: AssetId,
        skeleton_id: AssetId,
        remaining: &impl Fn() -> std::time::Duration,
    ) -> Result<sapphire_gameplay::body::BodyGraphAssets, LoadError> {
        let graph = self.preload_cpu::<GraphProgram>(graph_id, remaining)?;
        let skeleton = self.preload_cpu::<Skeleton>(skeleton_id, remaining)?;
        let mut ids: Vec<_> = graph.view().clip_ids().collect();
        ids.sort_unstable();
        ids.dedup();
        let clips = ids
            .into_iter()
            .map(|id| self.preload_cpu::<Clip>(id, remaining).map(|clip| (id, clip)))
            .collect::<Result<_, _>>()?;
        Ok(sapphire_gameplay::body::BodyGraphAssets { graph, skeleton_id, skeleton, clips })
    }

    /// Whether a mounted pack holds the asset `id`: what a kind of enemy asks before holding its skeleton's
    /// ragdoll profile, which a skeleton with no humanoid map doesn't cook (M6 A13).
    pub fn contains(&self, id: AssetId) -> bool {
        self.server.contains(id)
    }

    /// A newly uploaded model's skeleton, already resident as its dependency.
    pub(crate) fn model_skeleton(&mut self, id: AssetId) -> Option<Handle<Skeleton>> {
        self.server.load(id).ok().filter(|handle| self.read(handle).is_some())
    }

    /// Reads a held asset, while it's resident.
    pub fn read<T: Asset>(&self, handle: &Handle<T>) -> Option<T::View<'_>> {
        self.server.get(handle)
    }

    /// The version a held asset is at: a new one means hot reload replaced it. Allocates nothing.
    pub fn version_of<T: Asset>(&self, handle: &Handle<T>) -> u32 {
        self.server.generation(handle)
    }

    /// The mesh `id` on the renderer, once it's there.
    pub fn mesh_on_renderer(&self, id: AssetId) -> Option<MeshHandle> {
        self.gpu.meshes.get(&id).map(|held| held.object.handle)
    }

    /// Keeps a copy of the mesh `id` while uploaded, for what's derived from it. Ask before loading
    /// to make the copy on the decode job. For an already uploaded mesh this waits for one reread.
    pub fn keep_mesh_copy(&mut self, id: AssetId) {
        self.register_mesh_copy(id);
        if self.mesh_on_renderer(id).is_some()
            && let Err(error) = self.finish_mesh_copy(id, &mut None, true)
        {
            tracing::warn!(target: LOG_TARGET, %id, %error, "could not copy the uploaded mesh");
        }
    }

    /// Register before any request can start the mesh's read. Only future reads supply a copy.
    pub(crate) fn register_mesh_copy(&mut self, id: AssetId) {
        if id == self.gpu.character && self.gpu.keep_character {
            return;
        }
        if !self.gpu.kept_meshes.iter().any(|(kept, _)| *kept == id) {
            self.gpu.kept_meshes.push((id, None));
        }
        self.server.keep_mesh_copy(id);
    }

    /// After upload, poll for a late copy if needed. Only a loading screen or capture waits.
    pub(crate) fn finish_mesh_copy(
        &mut self,
        id: AssetId,
        pending: &mut Option<MeshCopyRead>,
        wait: bool,
    ) -> Result<bool, LoadError> {
        if self.mesh_copy(id).is_some() {
            return Ok(true);
        }
        let held = self.gpu.meshes.get(&id).ok_or(LoadError::Removed(id))?;
        let (_, copy) = self
            .gpu
            .kept_meshes
            .iter_mut()
            .find(|(kept, _)| *kept == id)
            .ok_or(LoadError::CpuBytesReleased(id))?;
        if pending.as_ref().is_none_or(|read| read.slot != held.slot || read.generation != held.generation) {
            *pending = Some(MeshCopyRead {
                slot: held.slot,
                generation: held.generation,
                start: Stopwatch::start(),
                result: self.server.read_uploaded_mesh(id, held.slot, held.generation)?,
            });
        }
        let read = pending.as_ref().expect("started above");
        let remaining = LANDS_WITHIN.saturating_sub(read.start.elapsed());
        let mesh = if wait {
            sapphire_core::frame_loads::count(sapphire_core::frame_loads::LoadWork::Read);
            read.result.recv_timeout(remaining).map_err(|_| LoadError::Stalled { id })??
        } else {
            match read.result.try_recv() {
                Ok(result) => result?,
                Err(mpsc::TryRecvError::Empty) if !remaining.is_zero() => return Ok(false),
                Err(_) => return Err(LoadError::Stalled { id }),
            }
        };
        *copy = Some(mesh);
        *pending = None;
        Ok(true)
    }

    /// The copy [`Self::keep_mesh_copy`] kept of the mesh `id`, as last uploaded.
    pub fn mesh_copy(&self, id: AssetId) -> Option<&Mesh> {
        if id == self.gpu.character
            && let Some(mesh) = self.character_mesh()
        {
            return Some(mesh);
        }
        self.gpu.kept_meshes.iter().find(|(kept, _)| *kept == id)?.1.as_ref()
    }

    /// Loads the playable kind `look` (M5 C7, C8): its mesh, if it isn't the character's, until it's on
    /// `renderer`, with a copy kept ([`Self::keep_mesh_copy`]); its rig until it is resident; and the skeleton
    /// its kept mesh names, CPU data, which nothing uploads ([`Self::rig_of`], [`Self::skeleton_of`] and
    /// [`Self::mesh_of`] read them). They stay loaded from then on, kept by the kind; loading it again replaces
    /// them. Kinds load side by side, each answering only to its own ID, so a party of several kinds draws
    /// each of its members as itself.
    pub(crate) fn load_playable(
        &mut self,
        look: &PlayableLook,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<(), AppInitError> {
        // A kind on a mesh of its own holds it, as a kind of enemy does; one on the character's shares it.
        let mesh = if look.mesh == self.character_id {
            None
        } else {
            self.keep_mesh_copy(look.mesh);
            let mesh = self.hold::<Mesh>(look.mesh, renderer, gpu).map_err(|error| {
                AppInitError::msg(format!("the playable kind {}'s mesh didn't load: {error}", look.kind))
            })?;
            Some(mesh)
        };
        // Even a CPU-only wait drains pending uploads for unrelated resources. Route each through
        // the same uploader and validate the candidate before changing the active look.
        let rig = self
            .hold::<CharacterRig>(look.rig, renderer, gpu)
            .map_err(|error| AppInitError::msg(format!("the character rig didn't load: {error}")))?;
        let kept = if mesh.is_some() { self.mesh_copy(look.mesh) } else { self.character_mesh() };
        let skeleton_id = kept.and_then(|mesh| mesh.skin.as_ref()?.skeleton);
        let skeleton = skeleton_id
            .map(|id| self.hold::<Skeleton>(id, renderer, gpu))
            .transpose()
            .map_err(|error| AppInitError::msg(format!("the character's skeleton didn't load: {error}")))?;
        if let Some(skeleton) = &skeleton {
            let read = self
                .server
                .get(skeleton)
                .ok_or_else(|| AppInitError::msg("the character's skeleton isn't resident"))?;
            look.weapon_joint(read).map_err(AppInitError::msg)?;
        } else if look.held.is_some() {
            return Err(AppInitError::msg("the character needs a skeleton to hold a weapon"));
        }
        // A kind with no cooked ragdoll profile plays its authored defeat.
        let ragdoll = skeleton_id
            .map(CookedRagdoll::id)
            .filter(|&id| self.server.contains(id))
            .map(|id| self.hold::<CookedRagdoll>(id, renderer, gpu))
            .transpose()
            .map_err(|error| {
                AppInitError::msg(format!("the character's ragdoll profile didn't load: {error}"))
            })?;
        let body = MeshBody::load(look.mesh, self, renderer, gpu)
            .map_err(|error| AppInitError::msg(format!("the character's body didn't load: {error}")))?;
        let skeleton_version = skeleton.as_ref().map_or(0, |skeleton| self.server.generation(skeleton));
        let mesh_version = mesh
            .as_ref()
            .map_or_else(|| self.server.generation(&self.character), |mesh| self.server.generation(mesh));
        let versions = (mesh_version, self.server.generation(&rig), skeleton_version);
        // Its own motion, CPU data, checked against its rig (M5 C4).
        let motion = match look.motion {
            Some(id) => {
                let handle = self.hold::<Motion>(id, renderer, gpu).map_err(|error| {
                    AppInitError::msg(format!(
                        "the playable kind {}'s motion didn't load: {error}",
                        look.kind
                    ))
                })?;
                let read = self.read_motion(look.kind, &handle, &rig).map_err(AppInitError::msg)?;
                Some(HeldMotion { version: self.server.generation(&handle), handle, motion: read })
            }
            None => None,
        };
        let mut held = HeldPlayable {
            look: look.clone(),
            mesh,
            rig,
            skeleton,
            ragdoll,
            body,
            versions,
            fit: None,
            motion,
            worn: None,
        };
        match self.playables.iter_mut().find(|held| held.look.kind == look.kind) {
            Some(loaded) => {
                // Loaded again, it keeps the look it wears while its document still lists it.
                held.worn = loaded.worn.take().filter(|(worn, _)| look.looks.contains(worn));
                *loaded = held;
            }
            None => self.playables.push(held),
        }
        Ok(())
    }

    /// Loads the timeline `id` until it's resident, and hands it back to be played: it holds nothing of the
    /// server's from then on.
    pub fn load_timeline(
        &mut self,
        id: AssetId,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<Arc<Timeline>, AppInitError> {
        let failed = |error: &dyn std::fmt::Display| AppInitError::msg(format!("the timeline {id}: {error}"));
        let assets = &mut self.gpu;
        let handle =
            self.server.load_with::<Timeline>(id, LoadPriority::Critical).map_err(|error| failed(&error))?;
        self.server
            .finish(&handle, |upload| assets.upload(upload, renderer, gpu))
            .map_err(|error| failed(&error))?;
        let timeline = self.server.get(&handle).ok_or_else(|| failed(&"not loaded"))?;
        Ok(Arc::new(Timeline::from_archived(timeline)))
    }

    /// Finds a unique cooked timeline for each digest across the shared and zone packs.
    /// Prefer [`Self::resolve_timelines`] when the presentation IDs are known.
    pub fn find_timelines(
        &mut self,
        digests: &[u64],
        zone: Option<&str>,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<Vec<Arc<Timeline>>, AppInitError> {
        let requests: Vec<_> = digests.iter().map(|&digest| (None, digest)).collect();
        self.resolve_timelines(&requests, zone, renderer, gpu)
    }

    /// Loads the requested timelines by ID and checks their simulation digests.
    /// A slot without an ID must have exactly one matching asset.
    pub fn resolve_timelines(
        &mut self,
        requests: &[(Option<AssetId>, u64)],
        zone: Option<&str>,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<Vec<Arc<Timeline>>, AppInitError> {
        let candidates = self.legacy_candidates(AssetKind::Timeline, requests, zone);
        resolve_presentations("timeline", requests, &candidates, |id| {
            let timeline = self.load_timeline(id, renderer, gpu)?;
            let digest = timeline.simulation.digest();
            Ok((timeline, digest))
        })
    }

    /// Loads the cooked dialogue `id` until it's resident, and hands it back to be walked: it holds nothing of
    /// the server's from then on. The server checked it as it loaded ([`Dialogue::read`]), and nothing in it
    /// is run: its conditions are source, whose digest finds the bytecode the game was built with (M7 ED12).
    pub fn load_dialogue(
        &mut self,
        id: AssetId,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<Arc<Dialogue>, AppInitError> {
        let failed = |error: &dyn std::fmt::Display| AppInitError::msg(format!("the dialogue {id}: {error}"));
        let assets = &mut self.gpu;
        let handle =
            self.server.load_with::<Dialogue>(id, LoadPriority::Critical).map_err(|error| failed(&error))?;
        self.server
            .finish(&handle, |upload| assets.upload(upload, renderer, gpu))
            .map_err(|error| failed(&error))?;
        let dialogue = self.server.get(&handle).ok_or_else(|| failed(&"not loaded"))?;
        Ok(Arc::new(Dialogue::from_archived(dialogue)))
    }

    /// Finds the cooked dialogue whose simulation half has each of `digests`, as [`Self::find_timelines`]
    /// finds timelines: what a game walks beside the dialogues its simulation loaded (M3 Q2b).
    pub fn find_dialogues(
        &mut self,
        digests: &[u64],
        zone: Option<&str>,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<Vec<Arc<Dialogue>>, AppInitError> {
        let requests: Vec<_> = digests.iter().map(|&digest| (None, digest)).collect();
        self.resolve_dialogues(&requests, zone, renderer, gpu)
    }

    /// Loads the requested dialogues by ID and checks their simulation digests.
    /// A slot without an ID must have exactly one matching asset.
    pub fn resolve_dialogues(
        &mut self,
        requests: &[(Option<AssetId>, u64)],
        zone: Option<&str>,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<Vec<Arc<Dialogue>>, AppInitError> {
        let candidates = self.legacy_candidates(AssetKind::Dialogue, requests, zone);
        resolve_presentations("dialogue", requests, &candidates, |id| {
            let dialogue = self.load_dialogue(id, renderer, gpu)?;
            let digest = dialogue.simulation.digest();
            Ok((dialogue, digest))
        })
    }

    fn legacy_candidates(
        &self,
        kind: AssetKind,
        requests: &[(Option<AssetId>, u64)],
        zone: Option<&str>,
    ) -> Vec<AssetId> {
        if requests.iter().all(|(id, _)| id.is_some()) {
            return Vec::new();
        }
        let packs = std::iter::once(PACK.to_owned()).chain(zone.map(sapphire_zone::pack_name));
        packs.flat_map(|pack| self.server.assets_of_kind(&pack, kind)).collect()
    }

    /// Mounts the audio pack, which nothing else reads, and loads the cue `id` with its sounds until
    /// they are resident, then hands back the cue and a copy of each sound to decode, but for those already
    /// in `read`, as cues sharing a sound would be, which it adds the rest to. Neither stays loaded: a
    /// mixer holds the decoded sound from then on.
    pub(crate) fn load_cue(
        &mut self,
        id: AssetId,
        read: &mut HashSet<AssetId>,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<(Cue, Vec<(AssetId, Sound)>), AppInitError> {
        let failed = |error: &dyn std::fmt::Display| AppInitError::msg(format!("the cue {id}: {error}"));
        self.mount_audio().map_err(|error| failed(&error))?;
        let assets = &mut self.gpu;
        let handle =
            self.server.load_with::<Cue>(id, LoadPriority::Critical).map_err(|error| failed(&error))?;
        finish_unless_ready(&mut self.server, &handle, |upload| assets.upload(upload, renderer, gpu))
            .map_err(|error| failed(&error))?;
        let cue = self.server.get(&handle).ok_or_else(|| failed(&"not loaded"))?.to_owned_cue();
        let sounds = self.read_sounds(&cue.sounds(), read, renderer, gpu).map_err(|error| failed(&error))?;
        Ok((cue, sounds))
    }

    /// Lets the asset server's cooked copies of `sounds` go (M6 U8b), once a mixer holds its own to stream from, so
    /// one copy of their bytes is resident, not two: `parents` first (voice lines before their cues, then the cues and
    /// the score), which hold their sounds as dependencies, and whose reads copied out what they needed. How many of
    /// `sounds` are gone afterwards, counted by residency after every unload: one something else still uses stays, and
    /// one the server evicted during the read counts as gone, not kept.
    pub(crate) fn let_go_audio(
        &mut self,
        parents: impl IntoIterator<Item = AssetId>,
        sounds: &[AssetId],
    ) -> usize {
        for parent in parents {
            self.server.unload(parent);
        }
        for &sound in sounds {
            self.server.unload(sound);
        }
        sounds.iter().filter(|&&sound| !self.server.is_resident(sound)).count()
    }

    /// The hash of asset `id`'s cooked bytes in the mounted pack that holds it (M6 U12b): what a pushed audio pack's
    /// reload compares with the hash it noted before the push. None if no mounted pack holds it.
    #[cfg(feature = "dev")]
    pub(crate) fn cooked_hash(&self, id: AssetId) -> Option<[u8; 32]> {
        self.server.cooked_hash(id)
    }

    /// Mounts the audio pack and reads `sounds` as [`Self::load_cue`] does a cue's, but for those in `read`
    /// (M6 U12b: a pushed pack's changed sounds, which no changed cue brought).
    #[cfg(feature = "dev")]
    pub(crate) fn load_sounds(
        &mut self,
        sounds: &[AssetId],
        read: &mut HashSet<AssetId>,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<Vec<(AssetId, Sound)>, AppInitError> {
        self.mount_audio().map_err(|error| AppInitError::msg(format!("the audio pack: {error}")))?;
        self.read_sounds(sounds, read, renderer, gpu)
            .map_err(|error| AppInitError::msg(format!("a sound: {error}")))
    }

    /// Loads the score `id` (M3 A1) as [`Self::load_cue`] does a cue: the score, and a copy of each of its
    /// stems but for those in `read`.
    pub(crate) fn load_score(
        &mut self,
        id: AssetId,
        read: &mut HashSet<AssetId>,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<(Score, Vec<(AssetId, Sound)>), AppInitError> {
        let failed = |error: &dyn std::fmt::Display| AppInitError::msg(format!("the score {id}: {error}"));
        self.mount_audio().map_err(|error| failed(&error))?;
        let assets = &mut self.gpu;
        let handle =
            self.server.load_with::<Score>(id, LoadPriority::Critical).map_err(|error| failed(&error))?;
        self.server
            .finish(&handle, |upload| assets.upload(upload, renderer, gpu))
            .map_err(|error| failed(&error))?;
        let score = self.server.get(&handle).ok_or_else(|| failed(&"not loaded"))?.to_owned_score();
        let stems: Vec<AssetId> = score.sounds().collect();
        let sounds = self.read_sounds(&stems, read, renderer, gpu).map_err(|error| failed(&error))?;
        Ok((score, sounds))
    }

    /// Chooses the voice language whose pack a read of voice lines mounts beside the base's (M6 U13b): the player's,
    /// set before the show's sounds are read, once the install holds it, as whoever holds the install says, and the
    /// base's until then. The next read mounts it, and a pack that won't mount is an error; one mounted for another
    /// language before stays until [`Self::unmount_voice_language`].
    pub fn set_voice_language(&mut self, locale: &str) {
        locale.clone_into(&mut self.voice_language);
    }

    /// Opens packs from `content` from then on (M6 U13b): the same release with a voice language's packs, downloaded
    /// while the game ran, placed over it. A pack mounted before reads on from where it was mounted.
    pub fn follow_content(&self, content: &sapphire_platform::ContentFs) {
        if let Some(io) = &self.io {
            io.follow(content.clone());
        }
    }

    /// The voice languages whose packs are mounted, in [`VOICE_LANGUAGES`]' order.
    #[must_use]
    pub fn mounted_voice_languages(&self) -> Vec<&'static str> {
        VOICE_LANGUAGES
            .into_iter()
            .filter(|language| self.server.is_mounted(&voice::pack_name(language)))
            .collect()
    }

    /// Unmounts `locale`'s voice pack (M6 U13b), before its files are deleted: a mounted pack is an open file, which
    /// Windows won't delete. A mount still on its way is cancelled, so it never ends on a file the delete took, and
    /// one that failed is forgotten, so the next asks again. Whether it was mounted. The base's can't be: every line
    /// falls back to it.
    ///
    /// Unmounting leaves the selection unchanged. After deleting the selected pack, call
    /// [`Self::set_voice_language`] with the installed fallback before reading lines again. Keep the
    /// player's preference separately so the pack can be selected again once installed.
    pub fn unmount_voice_language(&mut self, locale: &str) -> Result<bool, AppInitError> {
        if locale == BASE_VOICE_LANGUAGE {
            return Err(AppInitError::msg(format!("the base voice language {locale} stays mounted")));
        }
        let pack = voice::pack_name(locale);
        let state = self.server.mount_state(&pack);
        let mounted = matches!(state, MountState::Mounted);
        if !lets_go(&state) {
            return Ok(false);
        }
        self.server
            .unmount(&pack)
            .map_err(|error| AppInitError::msg(format!("the pack `{pack}`: {error}")))?;
        tracing::info!(target: LOG_TARGET, locale, pack, mounted, "a voice language's pack let go");
        Ok(mounted)
    }

    /// Mounts the base voice language's pack, and the chosen one's (M6 U13b): no other. Whoever chose it said the
    /// install holds it ([`Self::set_voice_language`]), so a pack that won't mount is an error.
    fn mount_voices(&mut self) -> Result<(), String> {
        let base = voice::pack_name(BASE_VOICE_LANGUAGE);
        if !self.server.is_mounted(&base) {
            self.server.mount_now(&base).map_err(|error| format!("the pack `{base}`: {error}"))?;
        }
        let chosen = &self.voice_language;
        if chosen.is_empty() || chosen == BASE_VOICE_LANGUAGE {
            return Ok(());
        }
        let pack = voice::pack_name(chosen);
        if self.server.is_mounted(&pack) {
            return Ok(());
        }
        self.server.mount_now(&pack).map_err(|error| format!("the pack `{pack}`: {error}"))
    }

    /// Loads one language's voice lines `id` (M3 A1), mounting the audio pack and the voice packs
    /// [`Self::mount_voices`] does first (M6 U11, U13b): `None` if they're in no mounted pack, a language the
    /// install doesn't hold or nobody chose. Their cues are loaded as any cue is.
    pub(crate) fn load_voice_lines(
        &mut self,
        id: AssetId,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<Option<VoiceLines>, AppInitError> {
        let failed =
            |error: &dyn std::fmt::Display| AppInitError::msg(format!("the voice lines {id}: {error}"));
        self.mount_audio().map_err(|error| failed(&error))?;
        self.mount_voices().map_err(|error| failed(&error))?;
        let assets = &mut self.gpu;
        let handle = match self.server.load_with::<VoiceLines>(id, LoadPriority::Critical) {
            Ok(handle) => handle,
            Err(LoadError::NotFound(_)) => return Ok(None),
            Err(error) => return Err(failed(&error)),
        };
        finish_unless_ready(&mut self.server, &handle, |upload| assets.upload(upload, renderer, gpu))
            .map_err(|error| failed(&error))?;
        Ok(Some(self.server.get(&handle).ok_or_else(|| failed(&"not loaded"))?.to_owned_lines()))
    }

    /// Starts making a voice language's lines resident through the asset server's asynchronous path (M6 U13b): its
    /// pack mounted, then `voices`' tables, the chosen language's line cues and their sounds loaded, at
    /// [`LoadPriority::Prefetch`], behind whatever the frame needs: of `voices`, the chosen pack's tables alone.
    /// Each [`Self::update`] moves them, and [`Self::poll_voice_language`] says once all are resident; while the
    /// residency lives they stay so, and the read after takes them as they are, with no update or wait.
    pub fn request_voice_language(&mut self, locale: &str, voices: &[AssetId]) -> VoiceResidency {
        self.set_voice_language(locale);
        VoiceResidency {
            locale: locale.to_owned(),
            voices: voices.to_vec(),
            step: Residing::Mounting,
            packs: [AUDIO_PACK.to_owned(), voice::pack_name(BASE_VOICE_LANGUAGE), voice::pack_name(locale)],
            asked: [false; 3],
            tables: Vec::new(),
            cues: Vec::new(),
            sounds: Vec::new(),
        }
    }

    /// Moves `residency` on, without waiting: `None` while its packs mount or its loads are in flight, then once
    /// whether all of it is resident. A pack that won't mount, or a table that won't load, is an error. A line's cue
    /// or sound that won't load is not (M6 Z3): it's settled, and the read after finds it so and leaves that line
    /// out, to fall back alone. Its handles keep its assets resident until it's dropped.
    pub fn poll_voice_language(
        &mut self,
        residency: &mut VoiceResidency,
    ) -> Option<Result<(), AppInitError>> {
        let locale = residency.locale.as_str();
        let failed = |error: &dyn std::fmt::Display| {
            AppInitError::msg(format!("the voice language {locale}: {error}"))
        };
        loop {
            match residency.step {
                Residing::Mounting => {
                    let mut mounting = false;
                    for (pack, asked) in residency.packs.iter().zip(&mut residency.asked) {
                        match poll_pack(&mut self.server, pack, asked) {
                            Ok(ready) => mounting |= !ready,
                            Err(error) => return Some(Err(failed(&error))),
                        }
                    }
                    if mounting {
                        return None;
                    }
                    // The chosen pack's tables alone: a table brings its cues and their sounds, and another
                    // language's would read its whole pack again.
                    let chosen = self.server.assets_of_kind(&residency.packs[2], AssetKind::VoiceLines);
                    residency.voices.retain(|id| chosen.contains(id));
                    for &id in &residency.voices {
                        match self.server.load_with::<VoiceLines>(id, LoadPriority::Prefetch) {
                            Ok(handle) => residency.tables.push(handle),
                            // In no mounted pack: a language the install doesn't hold.
                            Err(LoadError::NotFound(_)) => {}
                            Err(error) => return Some(Err(failed(&error))),
                        }
                    }
                    residency.step = Residing::Tables;
                }
                Residing::Tables => {
                    if let Err(waiting) = all_ready(&self.server, &residency.tables) {
                        return waiting.map(|error| Err(failed(&error)));
                    }
                    let mut cues = Vec::new();
                    for table in &residency.tables {
                        let Some(lines) = self.server.get(table) else { continue };
                        let lines = lines.to_owned_lines();
                        if lines.locale == locale {
                            cues.extend(lines.lines.iter().map(|line| line.cue));
                        }
                    }
                    cues.sort_unstable();
                    cues.dedup();
                    // A line's cue that won't load is the read's to leave out (M6 Z3).
                    residency.cues.extend(
                        cues.into_iter()
                            .filter_map(|id| self.server.load_with::<Cue>(id, LoadPriority::Prefetch).ok()),
                    );
                    residency.step = Residing::Cues;
                }
                Residing::Cues => {
                    if !all_settled(&self.server, &residency.cues) {
                        return None;
                    }
                    let mut sounds = Vec::new();
                    for cue in &residency.cues {
                        if let Some(cue) = self.server.get(cue) {
                            sounds.extend(cue.to_owned_cue().sounds());
                        }
                    }
                    sounds.sort_unstable();
                    sounds.dedup();
                    // As a cue's: a sound that won't load leaves its lines out at the read.
                    residency.sounds.extend(
                        sounds
                            .into_iter()
                            .filter_map(|id| self.server.load_with::<Sound>(id, LoadPriority::Prefetch).ok()),
                    );
                    residency.step = Residing::Sounds;
                }
                Residing::Sounds => {
                    if !all_settled(&self.server, &residency.sounds) {
                        return None;
                    }
                    residency.step = Residing::Resident;
                }
                Residing::Resident => return Some(Ok(())),
            }
        }
    }

    /// Why `held` didn't make cue `id` ready (M6 Z3), or None if it did: its load failed (it, or a sound of it), or
    /// no mounted pack has it, so the residency never loaded it.
    pub(crate) fn unready_cue(&self, held: &VoiceResidency, id: AssetId) -> Option<String> {
        match held.cues.iter().find(|cue| cue.id() == id).map(|cue| self.server.state(cue)) {
            Some(LoadState::Ready) => None,
            Some(LoadState::Failed(error)) => Some(error.to_string()),
            Some(LoadState::Loading) => Some("still loading".to_owned()),
            None => Some("not loaded by its language's residency".to_owned()),
        }
    }

    /// Waits across updates for the audio pack, cues and their sounds. Failed cues are skipped
    /// before the read so a missing asset never starts a synchronous retry on the frame.
    pub(crate) fn poll_zone_cues(
        &mut self,
        load: &mut ZoneResidency,
    ) -> Option<Result<Vec<AssetId>, String>> {
        if load.cues.is_none() {
            match poll_pack(&mut self.server, AUDIO_PACK, &mut load.asked) {
                Ok(true) => {}
                Ok(false) => return None,
                Err(error) => return Some(Err(error)),
            }
            load.cues = Some(
                load.ids
                    .iter()
                    .filter_map(|&id| self.server.load_with::<Cue>(id, LoadPriority::Prefetch).ok())
                    .collect(),
            );
        }
        let cues = load.cues.as_ref()?;
        if !all_settled(&self.server, cues) {
            return None;
        }
        if load.sounds.is_none() {
            let mut ids = Vec::new();
            for cue in cues {
                if let Some(cue) = self.server.get(cue) {
                    ids.extend(cue.to_owned_cue().sounds());
                }
            }
            ids.sort_unstable();
            ids.dedup();
            load.sounds = Some(
                ids.into_iter()
                    .filter_map(|id| self.server.load_with::<Sound>(id, LoadPriority::Prefetch).ok())
                    .collect(),
            );
        }
        let sounds = load.sounds.as_ref()?;
        if !all_settled(&self.server, sounds) {
            return None;
        }
        let ready_sound = |id: &AssetId| {
            sounds.iter().any(|sound| sound.id() == *id && self.server.state(sound) == LoadState::Ready)
        };
        load.ids.retain(|id| {
            let ready = cues
                .iter()
                .find(|cue| cue.id() == *id)
                .and_then(|cue| self.server.get(cue))
                .is_some_and(|cue| cue.to_owned_cue().sounds().iter().all(ready_sound));
            if !ready {
                tracing::warn!(target: LOG_TARGET, cue = %id, "a zone's ambience cue didn't load");
            }
            ready
        });
        Some(Ok(std::mem::take(&mut load.ids)))
    }

    /// Whether asset `id` is resident in the asset server: loaded and ready.
    #[must_use]
    pub fn is_resident(&self, id: AssetId) -> bool {
        self.server.is_resident(id)
    }

    /// Sets the asset server's budget for `kind` to `bytes` resident (a test's or a bench's, M6 U13b), until a tier
    /// sets them all again.
    pub fn set_resident_budget(&mut self, kind: AssetKind, bytes: u64) {
        self.server.set_budgets(self.server.budgets().with_resident(kind, bytes));
    }

    /// The cooked mouth curve of the voice sound `id` (M6 A24, the look-dev's `--face-said`), from the audio
    /// pack and the voice packs: a line's mouth read with no device, as a capture can. A tool asks for one sound by
    /// its ID, in whichever language it is, and a tool runs on a cook, which holds every language: so this mounts
    /// every voice pack the content opens, where the game's read mounts the base's and the chosen one's alone (M6
    /// U13b). Only the look-dev's capture asks, never the game. The sound doesn't stay loaded. A sound with no curve
    /// is an error: it was asked for to show one.
    pub(crate) fn load_mouth_curve(
        &mut self,
        id: AssetId,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<MouthCurve, AppInitError> {
        let failed = |error: &dyn std::fmt::Display| AppInitError::msg(format!("the sound {id}: {error}"));
        self.mount_audio().map_err(|error| failed(&error))?;
        for language in VOICE_LANGUAGES {
            let pack = voice::pack_name(language);
            match self.server.mount_now(&pack) {
                Ok(()) | Err(MountError::AlreadyMounted(_)) => {}
                // One a package left out: the sound is in another.
                Err(MountError::Io { .. }) => {}
                Err(error) => return Err(failed(&format!("the pack `{pack}`: {error}"))),
            }
        }
        let mut read = HashSet::new();
        let sounds = self.read_sounds(&[id], &mut read, renderer, gpu).map_err(|error| failed(&error))?;
        let (_, sound) = sounds.into_iter().next().ok_or_else(|| failed(&"not loaded"))?;
        sound.mouth.ok_or_else(|| failed(&"it has no mouth curve: it isn't a voice's"))
    }

    /// Loads the mix `id` (M6 U2), checked as its cook checked it.
    pub(crate) fn load_mix(
        &mut self,
        id: AssetId,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<Mix, AppInitError> {
        let failed = |error: &dyn std::fmt::Display| AppInitError::msg(format!("the mix {id}: {error}"));
        self.mount_audio().map_err(|error| failed(&error))?;
        let assets = &mut self.gpu;
        let handle =
            self.server.load_with::<Mix>(id, LoadPriority::Critical).map_err(|error| failed(&error))?;
        self.server
            .finish(&handle, |upload| assets.upload(upload, renderer, gpu))
            .map_err(|error| failed(&error))?;
        Ok(self.server.get(&handle).ok_or_else(|| failed(&"not loaded"))?.to_mix())
    }

    /// Loads the effects library `id` (M6 N1), from the shared pack: what a game's cue table names for its
    /// cues and sword trails. Read and checked as a document is, which the cook already did once, so a library
    /// that fails here is content cooked by another build. Waits for nothing else that's loading.
    pub fn load_effects(&mut self, id: AssetId) -> Result<EffectLibrary, AppInitError> {
        let failed =
            |error: &dyn std::fmt::Display| AppInitError::msg(format!("the effects library {id}: {error}"));
        let handle =
            self.server.load_with::<Effects>(id, LoadPriority::Critical).map_err(|error| failed(&error))?;
        let stopwatch = Stopwatch::start();
        let remaining = || BATCH_WAIT.saturating_sub(stopwatch.elapsed());
        self.server.finish_without_uploads(&handle, &remaining).map_err(|error| failed(&error))?;
        let effects = self.server.get(&handle).ok_or_else(|| failed(&"not loaded"))?;
        EffectLibrary::from_ron(effects.library()).map_err(|error| failed(&error))
    }

    /// Loads the painted sheets `library`'s emitters name (M6 N4b), from the shared pack, and uploads them as its
    /// effects atlas from `top` down ([`crate::vfx::atlas_top`]): what its effects world shows them by
    /// (`VfxWorld::set_sheets`), each sheet's ID and where the atlas holds it, and the atlas, which the caller lets
    /// go with the library (`Renderer::release_effect_atlas`). `None` for a library that names none, which uploads
    /// nothing. The asset server lets the cooked sheets go once they're up.
    pub fn load_effect_atlas(
        &mut self,
        library: &EffectLibrary,
        top: AtlasTop,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<Option<LoadedAtlas>, AppInitError> {
        let ids = library.sheets();
        if ids.is_empty() {
            return Ok(None);
        }
        let failed = |id: AssetId, error: &dyn std::fmt::Display| {
            AppInitError::msg(format!("the effect sheet {id}: {error}"))
        };
        let stopwatch = Stopwatch::start();
        let remaining = || BATCH_WAIT.saturating_sub(stopwatch.elapsed());
        let handles = ask_batch::<EffectSheet>(&mut self.server, &ids).map_err(AppInitError::msg)?;
        for handle in &handles {
            self.server
                .finish_without_uploads(handle, &remaining)
                .map_err(|error| failed(handle.id(), &error))?;
        }
        let sheets = ids
            .iter()
            .zip(&handles)
            .map(|(&id, handle)| self.server.get(handle).ok_or_else(|| failed(id, &"not loaded")))
            .collect::<Result<Vec<_>, _>>()?;
        let atlas = renderer
            .load_effect_atlas(gpu, &sheets, top)
            .map_err(|error| AppInitError::msg(format!("an effects atlas: {error}")))?;
        let table = ids.into_iter().zip(atlas.sheets.iter().copied()).collect();
        Ok(Some(LoadedAtlas { atlas, sheets: table }))
    }

    fn mount_audio(&mut self) -> Result<(), MountError> {
        if !self.server.is_mounted(AUDIO_PACK) {
            self.server.mount_now(AUDIO_PACK)?;
        }
        Ok(())
    }

    /// Each of `sounds` not in `read` yet, resident and then copied out to decode, added to `read`. On an error none
    /// of them is added, so a voice line's cue that fails (M6 Z3) takes no sound from a cue read after it.
    fn read_sounds(
        &mut self,
        sounds: &[AssetId],
        read: &mut HashSet<AssetId>,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<Vec<(AssetId, Sound)>, String> {
        let assets = &mut self.gpu;
        let mut out = Vec::with_capacity(sounds.len());
        for &sound in sounds {
            if read.contains(&sound) || out.iter().any(|(id, _)| *id == sound) {
                continue;
            }
            let handle = self
                .server
                .load_with::<Sound>(sound, LoadPriority::Critical)
                .map_err(|error| error.to_string())?;
            finish_unless_ready(&mut self.server, &handle, |upload| assets.upload(upload, renderer, gpu))
                .map_err(|error| error.to_string())?;
            let cooked = self.server.get(&handle).ok_or("a sound isn't loaded")?;
            out.push((sound, cooked.to_sound()));
        }
        read.extend(out.iter().map(|(id, _)| *id));
        Ok(out)
    }

    /// Mounts the packs a screen reads, which nothing else does, and loads `screens`, the tables
    /// of their languages and every font of the chains until they are resident, handing them back as
    /// plain data. None of them stays loaded: the trees and the shaper hold what they need.
    pub fn load_screens(
        &mut self,
        screens: &[AssetId],
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<ScreenAssets, AppInitError> {
        self.read_screens(screens, Some((renderer, gpu)))
    }

    /// As [`Self::load_screens`], before there's a renderer: a boot screen's (M4 H2). Decode without
    /// uploading so unrelated work, including the character's meshes, waits for the renderer.
    pub fn load_screens_alone(&mut self, screens: &[AssetId]) -> Result<ScreenAssets, AppInitError> {
        self.read_screens(screens, None)
    }

    fn read_screens(
        &mut self,
        screens: &[AssetId],
        renderer: Option<(&mut Renderer, &GpuContext)>,
    ) -> Result<ScreenAssets, AppInitError> {
        let failed = |error: &dyn std::fmt::Display| AppInitError::msg(format!("a screen: {error}"));
        for pack in [FONTS_PACK, UI_PACK, LOC_PACK] {
            if !self.server.is_mounted(pack) {
                self.server
                    .mount_now(pack)
                    .map_err(|error| failed(&format!("the pack `{pack}`: {error}")))?;
            }
        }
        let server = &mut self.server;
        let stopwatch = Stopwatch::start();
        let docs = ask_batch::<UiDocument>(server, screens).map_err(|error| failed(&error))?;
        let locales = ask_batch::<StringTable>(server, &LOCALES).map_err(|error| failed(&error))?;
        let chains = server
            .load_with::<FontChains>(FONT_CHAINS, LoadPriority::Critical)
            .map_err(|error| failed(&error))?;
        let mut batch = ScreenBatch {
            server,
            stopwatch,
            renderer: renderer.map(|(renderer, gpu)| (&mut self.gpu, renderer, gpu)),
        };

        let mut documents = Vec::with_capacity(docs.len());
        for doc in docs {
            documents.push(batch.read(&doc)?.view().to_owned_document().map_err(|error| failed(&error))?);
        }
        let mut tables = Vec::with_capacity(locales.len());
        for table in locales {
            tables.push(StringTable::read(batch.read(&table)?.view()).map_err(|error| failed(&error))?);
        }
        let mut ids: Vec<AssetId> = batch.read(&chains)?.view().font_ids().collect();
        ids.sort_unstable();
        ids.dedup();
        let mut fonts = Vec::with_capacity(ids.len());
        for font in ask_batch::<Font>(batch.server, &ids).map_err(|error| failed(&error))? {
            fonts.push(batch.read(&font)?.view().to_owned_font());
        }
        Ok(ScreenAssets { documents, tables, fonts })
    }

    /// Loads the clip `id` until it is resident: CPU data, which nothing uploads ([`Self::clip`] reads
    /// it). It stays loaded from then on.
    pub fn load_clip(
        &mut self,
        id: AssetId,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<(), AppInitError> {
        let clip = self.server.load_with(id, LoadPriority::Critical).map_err(AppInitError::msg)?;
        let assets = &mut self.gpu;
        let loaded = self.server.finish(&clip, |upload| assets.upload(upload, renderer, gpu));
        self.clip_version = self.server.generation(&clip);
        self.clip = Some(clip);
        for unloaded in self.server.take_unloaded() {
            self.gpu.unload(unloaded);
        }
        loaded.map_err(|error| AppInitError::msg(format!("the clip didn't load: {error}")))
    }

    /// The clip [`Self::load_clip`] loaded, and which version of it this is: a new version lands
    /// behind the same handle.
    pub fn clip(&self) -> Option<(&ArchivedClip, u32)> {
        let clip = self.clip.as_ref()?;
        Some((self.server.get(clip)?, self.server.generation(clip)))
    }

    /// Whether the clip has a new version since the last call or since [`Self::load_clip`], which a
    /// character's player may have to be made again for. Always false without a clip.
    pub(crate) fn take_clip_changed(&mut self) -> bool {
        let version = self.clip.as_ref().map_or(0, |clip| self.server.generation(clip));
        std::mem::replace(&mut self.clip_version, version) != version
    }

    /// Loads the graph of the playable kind `kind`, which [`Self::load_playable`] has loaded, until it and
    /// the clips it names are resident: CPU data, which nothing uploads ([`Self::graph_program_of`] and
    /// [`Self::graph_clips_of`] read them, by [`GraphKey::playable`]). They stay loaded from then on.
    pub fn load_graph(
        &mut self,
        kind: AssetId,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<(), AppInitError> {
        let graph = self
            .playable(kind)
            .map(|look| look.graph)
            .ok_or_else(|| AppInitError::msg(format!("no playable kind {kind} is loaded")))?;
        self.load_graph_of(GraphKey::playable(kind), None, graph, renderer, gpu)
    }

    /// Loads the graph `id` as [`Self::load_graph`] does a playable kind's, for `key`, who binds it against
    /// `skeleton` ([`Self::graph_clips_of`] reads it).
    pub fn load_graph_of(
        &mut self,
        key: GraphKey,
        skeleton: Option<Handle<Skeleton>>,
        id: AssetId,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<(), AppInitError> {
        let mut held = self.load_held_graph(id, renderer, gpu)?;
        held.skeleton = skeleton;
        held.acknowledged = held.version(&self.server, &self.source_revision_clock);
        match self.graphs.iter_mut().find(|(owner, _)| *owner == key) {
            Some((_, graph)) => *graph = held,
            None => self.graphs.push((key, held)),
        }
        Ok(())
    }

    /// `key`'s graph, if it's loaded.
    fn held_graph(&self, key: GraphKey) -> Option<&HeldGraph> {
        self.graphs.iter().find(|(owner, _)| *owner == key).map(|(_, held)| held)
    }

    fn load_held_graph(
        &mut self,
        id: AssetId,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<HeldGraph, AppInitError> {
        let graph = self.server.load_with(id, LoadPriority::Critical).map_err(AppInitError::msg)?;
        let assets = &mut self.gpu;
        let loaded = self.server.finish(&graph, |upload| assets.upload(upload, renderer, gpu));
        let mut held = HeldGraph {
            #[cfg(feature = "dev")]
            cooked: self.server.generation(&graph),
            #[cfg(feature = "dev")]
            pending: None,
            graph,
            clips: Vec::new(),
            source_revision: RefCell::new(SourceRevision::new()),
            acknowledged: 0,
            skeleton: None,
            #[cfg(feature = "dev")]
            live: None,
        };
        for unloaded in self.server.take_unloaded() {
            self.gpu.unload(unloaded);
        }
        loaded.map_err(|error| AppInitError::msg(format!("the graph {id} didn't load: {error}")))?;
        held.hold_clips(&mut self.server, &[]).map_err(AppInitError::msg)?;
        Ok(held)
    }

    /// Takes handles on the clips the graphs named here name now, which they keep loaded as their
    /// dependencies, with those their players have `in_use`: a new version may name others. A clip one can't
    /// hold leaves the others' held all the same, and the first failure is what returns. A graph live tuning
    /// took that can never bind gives way to the cook's here, once its clips have said so. Allocates, so only
    /// when [`Self::take_graph_changed`] says so.
    pub fn hold_graph_clips(&mut self, graphs: &[(GraphKey, &[AssetId])]) -> Result<(), LoadError> {
        let held = self.hold_clips_of_graphs(graphs);
        #[cfg(feature = "dev")]
        if self.let_go_of_graphs_that_never_fit() {
            return self.hold_clips_of_graphs(graphs);
        }
        held
    }

    fn hold_clips_of_graphs(&mut self, graphs: &[(GraphKey, &[AssetId])]) -> Result<(), LoadError> {
        let mut held_all = Ok(());
        for (key, in_use) in graphs {
            if let Some((_, held)) = self.graphs.iter_mut().find(|(owner, _)| owner == key) {
                held_all = held_all.and(held.hold_clips(&mut self.server, in_use));
            }
        }
        held_all
    }

    /// The program the character binds: the graph of the kind it draws as ([`Self::character_kind`]).
    pub fn character_graph(&self) -> Result<GraphProgram, String> {
        let kind = self.character_kind.ok_or("the character draws as no playable kind")?;
        self.graph_program_of(GraphKey::playable(kind))
    }

    /// The program `key` binds: the one live tuning took, or the one it loaded.
    pub fn graph_program_of(&self, key: GraphKey) -> Result<GraphProgram, String> {
        let held = self.held_graph(key).ok_or_else(|| format!("the graph of `{key}` isn't loaded"))?;
        held.program(&self.server)
    }

    /// Loads the clips an edited graph of `owner`'s names, until they're resident, keeping those its player
    /// has `in_use`: it goes on until its next state's start. Fails on a clip nothing cooked, keeping
    /// what's held. They wait for the edit to bind or fail, and the next call lets go of what nothing reads.
    #[cfg(feature = "dev")]
    pub fn hold_clips_of(
        &mut self,
        owner: GraphKey,
        graph: &GraphProgram,
        in_use: &[AssetId],
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<(), String> {
        let current = self.held_graph(owner).map_or(Vec::new(), |held| held.clips.clone());
        let mut held = Vec::with_capacity(graph.clips.len());
        for clip in &graph.clips {
            if let Some(found) = current.iter().find(|(id, _)| *id == clip.id) {
                held.push(found.clone());
                continue;
            }
            let failed = |error: &dyn std::fmt::Display| format!("clip `{}`: {error}", clip.name);
            let handle = self.server.load_with(clip.id, LoadPriority::Critical).map_err(|e| failed(&e))?;
            let assets = &mut self.gpu;
            let loaded = self.server.finish(&handle, |upload| assets.upload(upload, renderer, gpu));
            loaded.map_err(|e| failed(&e))?;
            held.push((clip.id, handle));
        }
        let held = keeping_held(held, &current, in_use);
        if let Some((_, current)) = self.graphs.iter_mut().find(|(key, _)| *key == owner) {
            current.clips = held;
            current.acknowledged = current.version(&self.server, &self.source_revision_clock);
        }
        Ok(())
    }

    /// Where each fighter's graph documents are, on a machine that has them: what a cook that lands is
    /// weighed against ([`newest_saved`]).
    #[cfg(feature = "dev")]
    pub fn read_graphs_from(&mut self, files: Vec<(GraphKey, PathBuf)>) {
        if self.graph_files != files {
            for (_, held) in &mut self.graphs {
                held.pending = None;
            }
            self.graph_files = files;
        }
    }

    /// Binds `owner` to `graph` from now on, until a cook lands, or to the cook's with none, and returns
    /// what it replaces.
    #[cfg(feature = "dev")]
    pub fn set_live_graph(&mut self, owner: GraphKey, graph: Option<GraphProgram>) -> Option<GraphProgram> {
        let (_, owned) = self.graphs.iter_mut().find(|(key, _)| *key == owner)?;
        // An explicit edit supersedes a source read already in flight.
        if let Some(job) = owned.pending.take() {
            owned.cooked = job.generation;
        }
        std::mem::replace(&mut owned.live, graph)
    }

    /// Why `graph` can't bind to `owner` as it stands, if no landing could change that. A clip still to
    /// land could, and so could one that doesn't fit its own skeleton, because the parts of a new version
    /// land apart. A clip cooked for another skeleton stays that, and so does what the rig doesn't have.
    /// A new rig that brings what a graph names can land after the graph, and then it counts as never
    /// fitting: the cook binds until the next save.
    #[cfg(feature = "dev")]
    fn never_fits(&self, owner: GraphKey, graph: &GraphProgram) -> Option<GraphBindError> {
        let clips = self.graph_clips_of(owner);
        let (skeleton, rig, morph_targets) = match owner.kind() {
            Some(kind) => {
                let morph_targets = self.mesh_of(kind)?.morph_targets.len();
                (self.held_playable(kind)?.skeleton.as_ref()?, Some(self.rig_of(kind)?), morph_targets)
            }
            None => (self.held_graph(owner)?.skeleton.as_ref()?, None, 0),
        };
        let error = GraphBinding::from_program(graph, self.server.get(skeleton)?, rig, morph_targets, &clips)
            .err()?;
        let could_land = match &error {
            GraphBindError::MissingClip { .. } => true,
            GraphBindError::WrongSkeleton { id, .. } => {
                let cooked_for = clips.clip(*id).and_then(|clip| clip.skeleton.as_ref().copied());
                cooked_for == Some(skeleton.id())
            }
            _ => false,
        };
        (!could_land).then_some(error)
    }

    /// Lets go of a graph live tuning took that never fits (`Self::never_fits`), which only shows once its
    /// clips are held, so that the cook's binds in its place: a cook that lands reads the file, which may
    /// say what live tuning refused. Returns whether it did, and then the graph names other clips, for
    /// [`Self::hold_graph_clips`] to hold.
    #[cfg(feature = "dev")]
    fn let_go_of_graphs_that_never_fit(&mut self) -> bool {
        let mut let_go = false;
        for index in 0..self.graphs.len() {
            let (owner, held) = &self.graphs[index];
            let owner = *owner;
            if held.pending.is_some() {
                continue;
            }
            let Some(error) = held.live.as_ref().and_then(|graph| self.never_fits(owner, graph)) else {
                continue;
            };
            tracing::warn!(target: LOG_TARGET, ?owner, %error, "the saved graph can't bind: the cook's does until the next save");
            self.set_live_graph(owner, None);
            let_go = true;
        }
        let_go
    }

    /// The clips the graph of the kind the character draws as names, as a frame's evaluation reads them: none
    /// while it draws as none. Allocates nothing.
    pub fn character_clips(&self) -> ClipTable<'_> {
        self.character_kind
            .map_or_else(ClipTable::empty, |kind| self.graph_clips_of(GraphKey::playable(kind)))
    }

    /// The clips `key`'s graph names, as a frame's evaluation reads them: none while it's not loaded.
    /// Allocates nothing.
    pub fn graph_clips_of(&self, key: GraphKey) -> ClipTable<'_> {
        self.held_graph(key)
            .map_or_else(ClipTable::empty, |held| held.table(&self.server, &self.source_revision_clock))
    }

    /// Ambient casts own their graph and clips independently of the playable graph list.
    pub(crate) fn cast_clips(
        &self,
        revision: &mut SourceRevision,
        graph: &Handle<GraphProgram>,
        clips: &[(AssetId, Handle<Clip>)],
    ) -> ClipTable<'_> {
        let version = revision.held(&self.server, &self.source_revision_clock, graph, clips);
        ClipTable::new(version, clips.iter().map(|(id, clip)| (*id, self.read(clip))))
    }

    /// Whether `key`'s graph holds the clip `id`, landed or not.
    #[cfg(feature = "dev")]
    pub fn holds_graph_clip(&self, key: GraphKey, id: AssetId) -> bool {
        self.held_graph(key).is_some_and(|held| held.clips.iter().any(|(clip, _)| *clip == id))
    }

    /// An opaque revision that changes with the exposed graph/clip source views. This is not
    /// a sum of generations or a count of reload events.
    pub fn graph_versions(&self) -> u64 {
        // Graph owners are only added or replaced, never removed. Every changed/replaced owner
        // draws from the same clock, so the newest held revision remains monotonic. A future
        // removal API must issue a revision rather than silently removing the maximum.
        self.graphs
            .iter()
            .map(|(_, held)| held.version(&self.server, &self.source_revision_clock))
            .max()
            .unwrap_or(0)
    }

    /// An edit for one that waits for the rest of a new version of itself. This edit may be all it waits
    /// for: a cook reads what was saved, so a graph that never fits can be the only one there is, and no
    /// landing would end that. So the edit gets the try a landing gets, `try_again`, which says if it still
    /// waits, and it starts over on it. If its other parts still don't fit the edit is refused, and it goes
    /// back to waiting for what it was, with the clips the edit's took the place of: the next landing needs
    /// them held to be seen.
    #[cfg(feature = "dev")]
    pub fn end_wait_on(
        &mut self,
        owner: GraphKey,
        graph: GraphProgram,
        bound: Result<(), String>,
        mut try_again: impl FnMut(&mut Self) -> bool,
    ) -> Result<(), String> {
        let refusal = match bound {
            Ok(()) => {
                let before = self.set_live_graph(owner, Some(graph));
                if !try_again(self) {
                    return Ok(());
                }
                self.set_live_graph(owner, before);
                "a new version of this character is still landing: push again once it has".to_owned()
            }
            Err(error) => format!("a new version of this character waits for a graph that binds: {error}"),
        };
        try_again(self);
        Err(refusal)
    }

    /// Whether a graph or a clip one names has a new version since the last call or since
    /// [`Self::load_graph`], which a character's graph has to be bound again for. Always false without a
    /// graph. In development a local save is compiled off-thread before announcing its
    /// owner's new cook. Other owners keep progressing independently.
    pub fn take_graph_changed(&mut self) -> bool {
        let mut changed = false;
        for (owner, held) in &mut self.graphs {
            #[cfg(not(feature = "dev"))]
            let _ = owner;
            #[cfg(feature = "dev")]
            {
                changed |= held.refresh(*owner, &self.graph_files, &self.server);
                if held.pending.is_some() {
                    continue;
                }
            }
            let version = held.version(&self.server, &self.source_revision_clock);
            changed |= std::mem::replace(&mut held.acknowledged, version) != version;
        }
        changed
    }

    /// The rig of the playable kind `kind`, which [`Self::load_playable`] loaded.
    pub(crate) fn rig_of(&self, kind: AssetId) -> Option<&ArchivedCharacterRig> {
        self.server.get(&self.held_playable(kind)?.rig)
    }

    /// The skeleton of the playable kind `kind`, which [`Self::load_playable`] loaded.
    pub(crate) fn skeleton_of(&self, kind: AssetId) -> Option<&ArchivedSkeleton> {
        self.server.get(self.held_playable(kind)?.skeleton.as_ref()?)
    }

    /// A ragdoll of the playable kind `kind`, which [`Self::load_playable`] loaded: by its skeleton's
    /// cooked profile (M6 A13), held to its mesh's body. `None` if the cook made no profile or no body.
    pub(crate) fn ragdoll_of(
        &self,
        kind: AssetId,
        pose: &sapphire_anim::CharacterPose,
    ) -> Result<Option<RagdollDriver>, String> {
        let Some(held) = self.held_playable(kind) else { return Ok(None) };
        let cooked = held.ragdoll.as_ref().and_then(|ragdoll| self.server.get(ragdoll));
        let (Some(cooked), Some(skeleton)) = (cooked, &held.skeleton) else { return Ok(None) };
        RagdollDriver::cooked(cooked, held.body.limits(skeleton, self)?, pose)
    }

    /// The body of the playable kind `kind`'s mesh, which [`Self::load_playable`] loaded, for a driver of it
    /// ([`GraphDriver::with_mesh_body`](crate::bodies::GraphDriver::with_mesh_body)). `None` if the cook made none.
    /// Allocates.
    pub(crate) fn body_of(&self, kind: AssetId) -> Result<Option<Arc<sapphire_body::Body>>, String> {
        let Some(held) = self.held_playable(kind) else { return Ok(None) };
        held.skeleton.as_ref().map_or(Ok(None), |skeleton| held.body.body(skeleton, self))
    }

    /// The mesh of the playable kind `kind` as last uploaded: its own, or the character's
    /// ([`Self::load_playable`]).
    pub(crate) fn mesh_of(&self, kind: AssetId) -> Option<&Mesh> {
        let held = self.held_playable(kind)?;
        if held.mesh.is_some() { self.mesh_copy(held.look.mesh) } else { self.character_mesh() }
    }

    /// [`Self::rig_of`], shared, for a worker to read.
    pub(crate) fn rig_resident_of(&self, kind: AssetId) -> Option<CpuResident<CharacterRig>> {
        self.server.cpu_resident(&self.held_playable(kind)?.rig)
    }

    /// [`Self::skeleton_of`], shared, for a worker to read.
    pub(crate) fn skeleton_resident_of(&self, kind: AssetId) -> Option<CpuResident<Skeleton>> {
        self.server.cpu_resident(self.held_playable(kind)?.skeleton.as_ref()?)
    }

    /// Loads the sky material, with the maps it names, until it is on `renderer`, and returns its
    /// handle: the sky's part of the load screen. It stays loaded from then on.
    pub fn sky_material(
        &mut self,
        renderer: &mut Renderer,
        gpu: &GpuContext,
    ) -> Result<MaterialHandle, AppInitError> {
        // Asking again tries a material that failed before, as the character does.
        let handle = self.server.load_with(self.sky_id, LoadPriority::Critical).map_err(AppInitError::msg)?;
        let assets = &mut self.gpu;
        let loaded = self.server.finish(&handle, |upload| assets.upload(upload, renderer, gpu));
        self.sky = Some(handle);
        for unloaded in self.server.take_unloaded() {
            self.gpu.unload(unloaded);
        }
        loaded.map_err(|error| AppInitError::msg(format!("the sky material didn't load: {error}")))?;
        Ok(self.gpu.materials.get(&self.sky_id).expect("a ready material was uploaded here").object)
    }

    /// Both load screens and trips release the previous zone's grid. The independently
    /// requested arcade grid remains available under a zone that supplies none.
    fn select_zone_grid(&mut self, grid: Option<Handle<ProbeGrid>>) {
        #[cfg(feature = "samples")]
        let grid = grid.or_else(|| self.probes.as_ref().map(|(_, grid)| grid.clone()));
        self.gpu.wanted_grid = grid.as_ref().map(Handle::id);
        self.zone_probes = grid;
    }

    /// The zone on stage's probe grid: what a tier's renderer takes in place of the one the renderer it replaces
    /// holds (M4 T3), from the bytes the server keeps of a grid (M5 M6).
    pub fn zone_probe_grid(&self) -> Option<&ArchivedProbeGrid> {
        self.zone_probes.as_ref().and_then(|grid| self.server.get(grid))
    }

    /// For a new renderer, which starts empty: sets the old one's objects aside and sends every
    /// asset through the upload queue again. Returns the old objects, for [`Self::keep_renderer`]
    /// if the new renderer is given up.
    pub fn renderer_rebuilt(&mut self) -> RendererAssets {
        self.server.reupload_all();
        let fresh = self.gpu.for_new_renderer();
        let previous = std::mem::replace(&mut self.gpu, fresh);
        RendererAssets(previous)
    }

    /// Goes back to the renderer whose objects `previous` holds, after a new one failed. Every
    /// asset is sent again, and the old renderer takes only what it lacks, so nothing it holds is
    /// uploaded twice and the handles the scene draws with stay valid.
    pub fn keep_renderer(&mut self, previous: RendererAssets) {
        self.gpu = previous.0;
        let server = &self.server;
        self.gpu.take_stale(|slot| server.is_live(slot));
        self.server.reupload_all();
    }

    /// The bytes of textures on the renderer, against the zone texture pool's budget (spec §3.4).
    #[must_use]
    pub fn texture_bytes(&self) -> u64 {
        self.gpu.texture_bytes
    }

    /// Reads pack `name` again after its file changed and reloads what changed: new versions reach the renderer
    /// through [`Self::update`], behind the handles the scene holds. Hot reload calls it in `dev` builds, and the
    /// editor through [`Self::take_cook`] (`tools`); a shipped game has neither, so it has no way to it.
    #[cfg(any(feature = "dev", feature = "tools"))]
    pub fn remount(&mut self, name: &str) -> Result<RemountReport, MountError> {
        #[cfg(feature = "dev")]
        check_stock_inputs(self.stock_inputs_locked, name)?;
        self.server.remount(name)
    }

    /// Keeps this arena's shared cooked inputs immutable for a configured stock fight.
    #[cfg(feature = "dev")]
    pub fn lock_stock_inputs(&mut self) {
        self.stock_inputs_locked = true;
    }

    #[cfg(feature = "dev")]
    pub fn stock_inputs_locked(&self) -> bool {
        self.stock_inputs_locked
    }

    /// Whether pack `name` is mounted.
    #[cfg(any(feature = "dev", feature = "tools"))]
    pub fn is_mounted(&self, name: &str) -> bool {
        self.server.is_mounted(name)
    }

    /// Takes a new cook of this content whose manifest is `release` (M6 T5, the editor's, `tools` only): holds every
    /// mount from here on to it, as a build without `dev` holds its packs to the manifest it stood on, and reads
    /// again each pack it names that's mounted. A pack the new cook moved an asset into is read again after the
    /// rest. What didn't take the cook keeps what it had and is named in what this returns.
    #[cfg(feature = "tools")]
    pub fn take_cook(&mut self, release: &Manifest) -> CookTaken {
        // A whole layout's sets are held for its next layout of the same cook alone: the new cook's are loaded anew.
        self.layout_sets = Vec::new();
        self.server.mount_only_released(release);
        let mut packs: Vec<String> = release
            .packs
            .iter()
            .map(|released| pack::pack_of_part(&released.name).0.to_owned())
            .filter(|name| self.server.is_mounted(name))
            .collect();
        packs.sort();
        packs.dedup();
        let mut taken = CookTaken::default();
        // A move can depend on another move. Retry conflicts while at least one old pack
        // was replaced in the last pass. Cycles and genuine duplicates stop on a stalled pass.
        while !packs.is_empty() {
            let before = taken.remounted.len();
            let mut conflicts = Vec::new();
            for pack in packs {
                match self.remount(&pack) {
                    Ok(report) => taken.remounted.push((pack, report)),
                    Err(error @ MountError::Duplicate { .. }) => conflicts.push((pack, error)),
                    Err(error) => taken.refused.push((pack, error)),
                }
            }
            if taken.remounted.len() == before {
                taken.refused.extend(conflicts);
                break;
            }
            packs = conflicts.into_iter().map(|(pack, _)| pack).collect();
        }
        taken
    }

    /// Hot reload's changes to loaded assets since the last call.
    #[cfg(any(feature = "dev", feature = "tools"))]
    pub fn take_changes(&mut self) -> Vec<AssetChange> {
        self.server.take_changes()
    }

    /// Every asset of `kind` the mounted packs hold with a name: see [`AssetServer::named`].
    pub fn named_assets(&self, kind: AssetKind) -> impl Iterator<Item = NamedAsset<'_>> {
        self.server.named(kind)
    }

    /// Takes a handle on a cooked set of moves, whose new versions then reach
    /// [`AssetChange::Reloaded`](sapphire_assets::AssetChange) (M2 T2). It loads as anything does, and
    /// stays. Fails for an asset no pack holds.
    #[cfg(feature = "dev")]
    pub fn hold_move_set(&mut self, id: AssetId) -> Result<Handle<sapphire_moves::MoveSet>, LoadError> {
        self.server.load_with(id, LoadPriority::Normal)
    }

    /// A cooked set of moves [`Self::hold_move_set`] holds, if it's loaded.
    #[cfg(feature = "dev")]
    pub fn move_set(
        &self,
        set: &Handle<sapphire_moves::MoveSet>,
    ) -> Option<&sapphire_moves::ArchivedMoveSet> {
        self.server.get(set)
    }

    /// The pack source the server reads through, which live link's connections plan pushes
    /// against (`dev` builds).
    #[cfg(feature = "dev")]
    pub fn live_packs(&self) -> Arc<LivePacks> {
        self.live_packs.clone()
    }

    /// Serves a pack pushed over live link from now on, and remounts it if it is mounted: what
    /// changed reaches the renderer through [`Self::update`], as a hot reload does. A pack the
    /// server refuses is served no more.
    #[cfg(feature = "dev")]
    pub fn apply_pack(&mut self, pack: PushedPack) -> Result<PackOutcome, MountError> {
        check_stock_inputs(self.stock_inputs_locked, pack.name())?;
        pack.apply(&self.live_packs, &mut self.server)
    }

    /// The asset server's counters (rule R9).
    pub fn stats(&self) -> AssetStats {
        self.server.stats()
    }

    /// Whether a read of a mounted pack failed since the last call ([`AssetServer::take_failed_reads`]).
    pub fn take_failed_reads(&mut self) -> bool {
        self.server.take_failed_reads()
    }

    /// Bytes handed to the uploader, including loads finished within a frame.
    #[must_use]
    pub fn uploaded_total(&self) -> u64 {
        self.server.uploaded_total()
    }

    /// Unloads every asset nothing holds or pins and frees the textures uploaded for them at once,
    /// rather than at the next [`Self::update`]: the response to a system memory warning (review
    /// PA-004, spec §6.3). Only what no handle holds goes, so what either app draws stays: the
    /// stage's character and sky, an open zone's cells and a zone coming next all hold handles to
    /// what they use, and an asset still loading isn't evictable. What goes is what reloads, rebuilds
    /// and a left zone gave up. A texture a frame in flight reads lives on in that frame (the GPU
    /// texture is shared), and their meshes and materials go from the next [`Self::update`] (see
    /// `GpuAssets::unload`). Returns the server's counters before and after.
    pub fn trim(&mut self) -> (AssetStats, AssetStats) {
        let before = self.server.stats();
        self.server.unload_unused();
        for unloaded in self.server.take_unloaded() {
            self.gpu.unload(unloaded);
        }
        (before, self.server.stats())
    }

    /// The answer to [`LifecycleEvent::LowMemory`](sapphire_platform::LifecycleEvent::LowMemory) on `os`, the
    /// one path the sandbox and the game both take (review PA-004, M6 X2): where the warning means pressure
    /// ([`Os::memory_warnings_are_pressure`], iOS or Android), [`Self::trim`], logged with what it freed,
    /// and the texture levels the streamer keeps past their need let go at the next update (M6 J4c).
    /// Android's platform layer has filtered out routine background notifications.
    pub fn memory_warning(&mut self, os: Os) -> Option<MemoryTrim> {
        if !os.memory_warnings_are_pressure() {
            return None;
        }
        // Levels the streamer keeps past their need while the pool has room are held, so `trim` can't take them:
        // they go at the next update's lowers (M6 J4c).
        self.gpu.levels.drop_kept();
        let (before, after) = self.trim();
        let resident = |stats: &AssetStats| stats.resident.iter().sum::<u64>();
        let trim = MemoryTrim {
            unloaded: after.unloads - before.unloads,
            assets: after.assets,
            resident_before: resident(&before),
            resident_after: resident(&after),
        };
        tracing::info!(
            target: LOG_TARGET,
            unloaded = trim.unloaded,
            assets = trim.assets,
            resident_before = trim.resident_before,
            resident_after = trim.resident_after,
            "memory warning: unused assets unloaded"
        );
        Some(trim)
    }
}

/// What [`Content::memory_warning`] freed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryTrim {
    /// Assets unloaded, and the assets the server still has a slot for.
    pub unloaded: u64,
    pub assets: u32,
    /// The asset server's resident bytes before and after.
    pub resident_before: u64,
    pub resident_after: u64,
}

/// The text of the last modified of `files`, if one reads.
#[cfg(feature = "dev")]
pub fn newest_text<'a>(files: impl Iterator<Item = &'a PathBuf>) -> Option<String> {
    let modified = |path: &&PathBuf| std::fs::metadata(path).and_then(|file| file.modified()).ok();
    std::fs::read_to_string(files.max_by_key(modified)?).ok()
}

/// Holds a zone's ambient cues and their sounds until they're copied into a decode job.
#[derive(Default)]
pub(crate) struct ZoneResidency {
    ids: Vec<AssetId>,
    asked: bool,
    cues: Option<Vec<Handle<Cue>>>,
    sounds: Option<Vec<Handle<Sound>>>,
}

impl ZoneResidency {
    pub(crate) fn new(ids: Vec<AssetId>) -> Self {
        Self { ids, ..Self::default() }
    }
}

/// A voice language's lines on their way to residency ([`Content::request_voice_language`], M6 U13b), the handles
/// holding what's loaded so far.
pub struct VoiceResidency {
    locale: String,
    voices: Vec<AssetId>,
    step: Residing,
    /// Audio, base voices and the chosen language's voices, fixed throughout the request.
    packs: [String; 3],
    /// A failure of a pack it asked for is its own, and one found failed before is asked again.
    asked: [bool; 3],
    tables: Vec<Handle<VoiceLines>>,
    cues: Vec<Handle<Cue>>,
    sounds: Vec<Handle<Sound>>,
}

impl VoiceResidency {
    /// The language it loads.
    #[must_use]
    pub fn locale(&self) -> &str {
        &self.locale
    }

    /// The voice tables it loads: once it's past its mount, the chosen pack's alone.
    #[must_use]
    pub fn tables(&self) -> &[AssetId] {
        &self.voices
    }
}

/// What a residency does about one of its packs, by its mount state, and whether it asked for that mount.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MountStep {
    Mounted,
    Wait,
    /// Ask for it: never asked, or a failure left before this residency, which a new mount clears and retries.
    Mount,
    /// Its own mount failed.
    Fail,
}

fn mount_step(state: &MountState<'_>, asked: bool) -> MountStep {
    match state {
        MountState::Mounted => MountStep::Mounted,
        MountState::Mounting => MountStep::Wait,
        MountState::Failed(_) if asked => MountStep::Fail,
        MountState::Failed(_) | MountState::Unmounted => MountStep::Mount,
    }
}

/// Starts an audio pack mount once and polls it without advancing or waiting on the server.
fn poll_pack(server: &mut AssetServer, pack: &str, asked: &mut bool) -> Result<bool, String> {
    let state = server.mount_state(pack);
    match mount_step(&state, *asked) {
        MountStep::Mounted => Ok(true),
        MountStep::Wait => Ok(false),
        MountStep::Fail => {
            let MountState::Failed(error) = state else { unreachable!() };
            Err(format!("the pack `{pack}`: {error}"))
        }
        MountStep::Mount => {
            server.mount(pack).map_err(|error| format!("the pack `{pack}`: {error}"))?;
            *asked = true;
            Ok(false)
        }
    }
}

/// Whether a pack in `state` is the server's to let go of: mounted, on its way or failed, so an unmount cancels a
/// pending mount and forgets a failed one.
fn lets_go(state: &MountState<'_>) -> bool {
    !matches!(state, MountState::Unmounted)
}

#[cfg(test)]
mod voice_mount_tests {
    use std::io;

    use super::*;

    #[test]
    fn a_pending_voice_mount_allocates_nothing_between_updates() {
        let mut content = new_renderer_tests::content();
        let mut voice = content.request_voice_language("ja", &[]);
        assert!(content.poll_voice_language(&mut voice).is_none());
        let (_, counts) = sapphire_core::alloc::count_in_scope(|| {
            for _ in 0..8 {
                assert!(content.poll_voice_language(&mut voice).is_none());
            }
        });
        if sapphire_core::alloc::PER_THREAD_COUNTS {
            assert_eq!(counts.allocations, 0);
        }
    }

    #[test]
    fn zone_prefetch_waits_for_updates_and_leaves_only_the_missing_cue_out() {
        use sapphire_assets::MemoryPackSource;
        use sapphire_assets::cue::CueNode;
        use sapphire_assets::pack::{Codec, PackAsset, write_pack};
        let [good, take, missing] = [12, 13, 14].map(|n| AssetId::from_bytes([n; 16]));
        let source = MemoryPackSource::new();
        let cue = Cue { play: CueNode::one_of(vec![take]), ..Cue::default() };
        let sound =
            Sound::from_vorbis(include_bytes!("../../../content/vo/en/perfect-dodge.ogg").to_vec()).unwrap();
        let pack = vec![
            PackAsset::encode(good, AssetKind::Cue, Codec::Lz4, &cue.to_cooked().unwrap(), vec![take], 3)
                .unwrap(),
            PackAsset::encode(take, AssetKind::Sound, Codec::Lz4, &sound.to_cooked().unwrap(), vec![], 3)
                .unwrap(),
        ];
        source.insert(AUDIO_PACK, write_pack(pack).unwrap());
        let mut content = new_renderer_tests::content_over(source);
        let mut load = ZoneResidency::new(vec![missing, good]);
        for _ in 0..8 {
            assert!(content.poll_zone_cues(&mut load).is_none());
        }
        for _ in 0..2_000 {
            content.server.update();
            if let Some(result) = content.poll_zone_cues(&mut load) {
                assert_eq!(result.unwrap(), [good]);
                assert!(content.is_resident(take));
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("audio pack did not settle");
    }

    /// A residency asks for a pack never asked for, waits on one mounting, and asks again for one that failed
    /// before it, which a new mount clears: only its own failure fails it (M6 U13b).
    #[test]
    fn a_residency_retries_a_mount_another_failed() {
        let error = MountError::Io { name: "vo_ja".to_owned(), source: io::Error::other("gone") };
        let failed = MountState::Failed(&error);
        assert_eq!(mount_step(&MountState::Unmounted, false), MountStep::Mount);
        assert_eq!(mount_step(&MountState::Mounting, true), MountStep::Wait);
        assert_eq!(mount_step(&MountState::Mounted, true), MountStep::Mounted);
        assert_eq!(mount_step(&failed, false), MountStep::Mount, "a failure before it is asked again");
        assert_eq!(mount_step(&failed, true), MountStep::Fail, "its own fails it");
    }

    /// A delete's unmount lets go of a mount on its way and one that failed, not only one mounted (M6 U13b).
    #[test]
    fn a_delete_cancels_a_mount_on_its_way() {
        let error = MountError::Io { name: "vo_ja".to_owned(), source: io::Error::other("gone") };
        assert!(lets_go(&MountState::Mounting), "a pending mount is cancelled");
        assert!(lets_go(&MountState::Failed(&error)), "a failed one is forgotten");
        assert!(lets_go(&MountState::Mounted));
        assert!(!lets_go(&MountState::Unmounted));
    }
}

/// Queue independent reads before waiting, preserving caller order and the server's admission policy.
fn ask_batch<T: Asset>(server: &mut AssetServer, ids: &[AssetId]) -> Result<Vec<Handle<T>>, LoadError> {
    ids.iter().map(|&id| server.load_with(id, LoadPriority::Critical)).collect()
}

struct ScreenBatch<'a> {
    server: &'a mut AssetServer,
    stopwatch: Stopwatch,
    renderer: Option<(&'a mut GpuAssets, &'a mut Renderer, &'a GpuContext)>,
}

impl ScreenBatch<'_> {
    fn read<T: Asset>(&mut self, handle: &Handle<T>) -> Result<CpuResident<T>, AppInitError> {
        let remaining = || BATCH_WAIT.saturating_sub(self.stopwatch.elapsed());
        let failed = |error: LoadError| AppInitError::msg(format!("a screen: {error}"));
        if let Some((assets, renderer, gpu)) = &mut self.renderer {
            self.server
                .finish_with_budget(handle, &remaining, |upload| assets.upload(upload, renderer, gpu))
                .map_err(failed)?;
        }
        self.server.finish_cpu(handle, &remaining).map_err(failed)
    }
}

/// [`AssetServer::finish`] for a handle not ready yet. One ready already (a voice residency's, M6 U13b) is taken as
/// it is: no update runs, so nothing is collected or evicted between a residency and its read, nothing is waited
/// on, and no upload budget is spent.
fn finish_unless_ready<T: Asset>(
    server: &mut AssetServer,
    handle: &Handle<T>,
    upload: impl FnMut(Upload<'_>) -> Result<(), UploadError>,
) -> Result<(), LoadError> {
    if server.state(handle) == LoadState::Ready {
        return Ok(());
    }
    server.finish(handle, upload)
}

/// Where a [`VoiceResidency`] is: each step's loads asked for once the step before is resident.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Residing {
    Mounting,
    Tables,
    Cues,
    Sounds,
    Resident,
}

/// Whether none of `handles` is still loading: each ready or failed.
fn all_settled<T: Asset>(server: &AssetServer, handles: &[Handle<T>]) -> bool {
    handles.iter().all(|handle| !matches!(server.state(handle), LoadState::Loading))
}

/// `Ok` once every one of `handles` is ready; else `Err(None)` while one loads, or `Err(Some(error))` once one
/// failed.
fn all_ready<T: Asset>(server: &AssetServer, handles: &[Handle<T>]) -> Result<(), Option<LoadError>> {
    let mut loading = false;
    for handle in handles {
        match server.state(handle) {
            LoadState::Ready => {}
            LoadState::Loading => loading = true,
            LoadState::Failed(error) => return Err(Some(error)),
        }
    }
    if loading { Err(None) } else { Ok(()) }
}

#[cfg(test)]
pub(crate) mod new_renderer_tests {
    use sapphire_assets::material::{AnimeCharacterMaterial, CharacterSurface, HairShading};
    use sapphire_assets::mesh::{
        MaterialSlot, PositionFormat, Submesh, VERTEX_COLOR_NEUTRAL, Vertex, VertexFlags,
    };
    use sapphire_assets::pack::{Codec, PackAsset, write_pack};
    use sapphire_assets::texture::Swizzle;
    use sapphire_assets::{AssetKind, LoadState, MemoryPackSource};

    use super::*;

    const CHARACTER: AssetId = AssetId::from_bytes([0x71; 16]);
    const OVERRIDES: MaterialOverrides =
        MaterialOverrides { hair_shadow_softness: None, hair_transmission: Some(0.8) };

    /// A material as a cook makes it, with `surface`.
    fn material(surface: CharacterSurface) -> Material {
        let swizzles = [Swizzle::IDENTITY; AnimeCharacterMaterial::TEXTURE_SLOTS.len()];
        let document = AnimeCharacterMaterial { surface, ..AnimeCharacterMaterial::default() };
        Material::from_document(&document, &swizzles).expect("a valid material")
    }

    /// Content over a pack in memory, with no platform and no renderer: all that deciding what a
    /// material uploads as takes.
    pub(crate) fn content() -> Content {
        content_over(MemoryPackSource::new())
    }

    /// As [`content`], over `source` with the character's pack added.
    pub(crate) fn content_over(source: MemoryPackSource) -> Content {
        content_sharing(source, Vec::new())
    }

    /// As [`content_over`], with `more` beside the character in its pack.
    fn content_sharing(source: MemoryPackSource, more: Vec<PackAsset>) -> Content {
        content_on(Arc::new(source), more)
    }

    fn content_on(source: Arc<MemoryPackSource>, more: Vec<PackAsset>) -> Content {
        let vertex = |position: [f32; 3]| Vertex {
            position,
            normal: [0.0, 0.0, 1.0],
            outline_normal: [0.0, 0.0, 1.0],
            uv: [0.0, 0.0],
            color: VERTEX_COLOR_NEUTRAL,
            flags: VertexFlags::NONE,
        };
        let mesh = Mesh::from_vertices(
            &[vertex([0.0, 0.0, 0.0]), vertex([1.0, 0.0, 0.0]), vertex([0.0, 1.0, 0.0])],
            vec![0, 1, 2],
            vec![Submesh { first_index: 0, index_count: 3, material: 0 }],
            vec![MaterialSlot::embedded("skin", material(CharacterSurface::Body))],
            PositionFormat::Unorm16,
        );
        let bytes = mesh.to_cooked().expect("cooked");
        let asset = PackAsset::encode(CHARACTER, AssetKind::Mesh, Codec::Lz4, &bytes, Vec::new(), 3);
        let assets = std::iter::once(asset.expect("encoded")).chain(more).collect();
        source.insert(PACK, write_pack(assets).expect("a pack"));
        #[cfg(feature = "dev")]
        let live_packs = Arc::new(LivePacks::new(source));
        #[cfg(feature = "dev")]
        let source = live_packs.clone();
        let budgets = AssetBudgets::UNLIMITED;
        let mut server = AssetServer::new(source, budgets);
        server.mount_now(PACK).expect("the pack");
        let character = server.load_with(CHARACTER, LoadPriority::Critical).expect("loading");
        Content::over_server(
            server,
            CHARACTER,
            character,
            SKY,
            #[cfg(feature = "dev")]
            live_packs,
        )
    }

    #[test]
    fn a_sheet_batch_submits_every_read_before_waiting_and_obeys_one_budget() {
        use std::sync::Mutex;

        #[derive(Default)]
        struct Delayed {
            source: MemoryPackSource,
            pending: Mutex<Option<Vec<ReadDone>>>,
        }

        impl PackSource for Delayed {
            fn open(&self, name: &str) -> io::Result<(PackFile, u64)> {
                self.source.open(name)
            }

            fn read(&self, file: PackFile, offset: u64, len: usize, priority: LoadPriority, done: ReadDone) {
                if let Some(pending) = self.pending.lock().unwrap().as_mut() {
                    pending.push(done);
                } else {
                    self.source.read(file, offset, len, priority, done);
                }
            }
        }

        let source = Arc::new(Delayed::default());
        let ids = [3, 1, 2].map(|n| AssetId::from_bytes([n; 16]));
        let sheets = ids.map(|id| {
            PackAsset::encode(id, AssetKind::EffectSheet, Codec::Lz4, &[0; 32], vec![], 3).unwrap()
        });
        source.source.insert("sheets", write_pack(Vec::from(sheets)).unwrap());
        let mut server = AssetServer::new(source.clone(), AssetBudgets::UNLIMITED);
        server.mount_now("sheets").unwrap();
        *source.pending.lock().unwrap() = Some(Vec::new());
        let handles = ask_batch::<EffectSheet>(&mut server, &ids).unwrap();
        let pending = source.pending.lock().unwrap().take().unwrap();
        assert_eq!(pending.len(), ids.len());
        let expired = || std::time::Duration::ZERO;
        for (handle, id) in handles.iter().zip(ids) {
            assert_eq!(handle.id(), id);
            assert_eq!(server.finish_without_uploads(handle, &expired), Err(LoadError::Stalled { id }));
            assert_eq!(
                server.finish_with_budget(handle, &expired, |_| Ok(())),
                Err(LoadError::Stalled { id })
            );
        }
        for done in pending {
            done(Err(io::Error::other("test ended")));
        }
    }

    #[cfg(feature = "tools")]
    #[test]
    fn taking_a_cook_follows_moves_until_only_true_conflicts_remain() {
        use sapphire_assets::manifest::ReleasedPack;
        let source = Arc::new(MemoryPackSource::new());
        let mut content = content_on(source.clone(), Vec::new());
        let write = |name: &str, ids: &[u8]| {
            let assets = ids
                .iter()
                .map(|&n| {
                    PackAsset::encode(
                        AssetId::from_bytes([n; 16]),
                        AssetKind::Mesh,
                        Codec::Lz4,
                        &[n; 32],
                        Vec::new(),
                        3,
                    )
                    .unwrap()
                })
                .collect();
            let bytes = write_pack(assets).unwrap();
            let pack = ReleasedPack {
                name: name.to_owned(),
                size: bytes.len() as u64,
                header_hash: pack::PackHeader::read(&bytes).unwrap().hash(),
                group: None,
            };
            source.insert(name, bytes);
            pack
        };
        for (name, ids) in [("a", &[1][..]), ("b", &[2, 5]), ("c", &[3, 6]), ("d", &[4])] {
            write(name, ids);
            content.mount_pack(name).unwrap();
        }
        let release = Manifest {
            packs: vec![write("a", &[1, 5]), write("b", &[2, 6]), write("c", &[3]), write("d", &[4, 3])],
            version: 2,
            expires: 0,
            min_app_build: 0,
            cook: "desktop".to_owned(),
            files: Vec::new(),
            successor_keys: Vec::new(),
        };
        let taken = content.take_cook(&release);
        assert_eq!(
            taken.remounted.iter().map(|(pack, _)| pack.as_str()).collect::<Vec<_>>(),
            ["c", "b", "a"]
        );
        assert_eq!(taken.refused.len(), 1);
        assert_eq!(taken.refused[0].0, "d");
        assert!(matches!(taken.refused[0].1, MountError::Duplicate { .. }));
    }

    #[test]
    fn a_variants_visible_materials_follow_its_bases_slots() {
        let (base, costume) = (MeshHandle::from_raw(0), MeshHandle::from_raw(1));
        let id = |n| AssetId::from_bytes([n; 16]);
        let slots = |first| MeshMaterials::Base(vec![None, Some(id(first)), Some(id(2)), Some(id(3))]);
        let edits = HashMap::from([(2, Some(id(4))), (3, None)]);
        let mut meshes = HashMap::from([(base, slots(1)), (costume, MeshMaterials::Variant { base, edits })]);
        assert_eq!(MeshMaterials::visible(costume, &meshes).collect::<Vec<_>>(), [id(1), id(4)]);
        meshes.insert(base, slots(5));
        assert_eq!(MeshMaterials::visible(costume, &meshes).collect::<Vec<_>>(), [id(5), id(4)]);
    }

    /// The hair transmission `content` would upload `hair` with.
    fn transmission(content: &Content, hair: &Material) -> Option<f32> {
        let bytes = hair.to_cooked().expect("cooked");
        let cooked = Material::read(&bytes).expect("a valid material");
        let edited = content.gpu.overridden(cooked).expect("reads")?;
        let mut edited = Material::read(&edited).expect("a valid material").to_material().expect("reads");
        let mut strength = None;
        edited.edit_anime_character(|params| strength = Some(params.surface[3]));
        strength
    }

    /// The windowed app sets the overrides and then makes its renderer, and a lost device or a new tier
    /// makes another: every one of them starts with `renderer_rebuilt`, which had dropped the overrides,
    /// so `--hair-transmission` and `--hair-shadow-softness` only ever reached a capture.
    #[test]
    fn a_new_renderer_uploads_what_the_command_line_changed() {
        let hair = material(CharacterSurface::Hair(HairShading::default()));
        let mut content = content();
        assert_eq!(transmission(&content, &hair), None, "nothing's asked yet");
        content.override_materials(OVERRIDES);
        assert_eq!(transmission(&content, &hair), Some(0.8));

        let previous = content.renderer_rebuilt();
        assert_eq!(transmission(&content, &hair), Some(0.8), "the renderer the app starts with");
        let _ = content.renderer_rebuilt();
        assert_eq!(transmission(&content, &hair), Some(0.8), "and one after a device loss or a tier change");
        content.keep_renderer(previous);
        assert_eq!(transmission(&content, &hair), Some(0.8), "and going back to one that was kept");
    }

    /// A cooked effects library loads from the shared pack as the library it was, and one that no longer reads
    /// (cooked by a build whose effects differ) is an error naming it, not a panic.
    #[test]
    fn an_effects_library_loads_as_the_document_said() {
        let shipped = EffectLibrary::default_effects();
        let pack = |id: AssetId, library: String| {
            let bytes = Effects { library, sheets: Vec::new() }.to_cooked().expect("cooked");
            PackAsset::encode(id, AssetKind::Effects, Codec::Lz4, &bytes, Vec::new(), 3).expect("encoded")
        };
        let (good, bad) = (AssetId::from_bytes([0x51; 16]), AssetId::from_bytes([0x52; 16]));
        let stale =
            shipped.to_ron().expect("written").replacen("lifetime: (0.08, 0.1)", "lifetime: (0.1, 0.08)", 1);
        let assets = vec![pack(good, shipped.to_ron().expect("written")), pack(bad, stale)];
        let mut content = content_sharing(MemoryPackSource::new(), assets);
        assert_eq!(content.load_effects(good).expect("loads"), shipped);
        let error = content.load_effects(bad).expect_err("a backward lifetime").to_string();
        assert!(error.contains(&bad.to_string()) && error.contains("lifetime"), "{error}");
    }

    /// M6 U8b, after its second review: a streamed stem the mixer holds its own copy of is let go by the asset
    /// server only once the score that holds it as a dependency is: unloading the sound alone keeps it, and
    /// [`Content::let_go_audio`] lets the parent go first, so the server holds none of its cooked bytes.
    #[test]
    fn a_streamed_sound_is_let_go_after_the_score_that_holds_it() {
        let score_id = AssetId::from_bytes([0x5c; 16]);
        let stem_id = AssetId::from_bytes([0x5d; 16]);
        let vorbis = std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../content/audio/generated/music/lantern_pulse.ogg"),
        )
        .expect("the stem is in the tree");
        let stem = Sound::from_vorbis(vorbis).expect("cooks");
        let pulse =
            sapphire_assets::score::Stem { name: "pulse".to_owned(), sound: stem_id, intensity: Vec::new() };
        let score = Score {
            tempo_bpm: 120.0,
            beats_per_bar: 4,
            segments: vec![sapphire_assets::score::Segment {
                name: "main".to_owned(),
                bars: 4,
                stems: vec![pulse],
            }],
            phases: vec![sapphire_assets::score::Phase {
                name: "running".to_owned(),
                segment: "main".to_owned(),
                play: vec!["pulse".to_owned()],
            }],
            transitions: Vec::new(),
            intensity: None,
            fade_beats: 1.0,
            volume_db: 0.0,
        };
        let encode = |id, kind, bytes: &[u8], dependencies| {
            PackAsset::encode(id, kind, Codec::Lz4, bytes, dependencies, 3).expect("encoded")
        };
        let assets = vec![
            encode(stem_id, AssetKind::Sound, &stem.to_cooked().expect("cooked"), Vec::new()),
            encode(score_id, AssetKind::Score, &score.to_cooked().expect("cooked"), vec![stem_id]),
        ];
        let mut content = content_sharing(MemoryPackSource::new(), assets);
        let forever = || std::time::Duration::from_secs(10);
        let handle = content.server.load_with::<Score>(score_id, LoadPriority::Critical);
        let handle = handle.expect("loading");
        content.server.finish_without_uploads(&handle, &forever).expect("the score and its stem load");
        drop(handle);
        assert!(content.server.is_resident(stem_id), "read, and held by the score");
        let cooked = content.server.in_use(AssetKind::Sound);
        assert!(cooked > 0, "the stem's cooked bytes");

        assert_eq!(content.let_go_audio([], &[stem_id]), 0, "the score still holds it");
        assert!(content.server.is_resident(stem_id));
        assert_eq!(content.let_go_audio([score_id], &[stem_id]), 1, "the score first, then the stem");
        assert!(!content.server.is_resident(stem_id) && !content.server.is_resident(score_id));
        assert_eq!(content.server.in_use(AssetKind::Sound), 0, "none of its {cooked} cooked bytes stay");
        // Counted by residency: one the server holds no copy of (evicted during the read, say) is gone, not kept.
        let never_loaded = AssetId::from_bytes([0x5e; 16]);
        assert_eq!(content.let_go_audio([], &[never_loaded]), 1, "not resident, so not kept");
    }

    /// A stand finds its zone while something else's upload is queued, as a boot's, a restart's or a trip's
    /// can be: the zone needs no uploader, and the other upload stays queued for the frame's. `find_zone` drove
    /// `finish` with an uploader that panicked, and `finish` hands over every queued upload (M4 H8).
    #[test]
    fn a_zone_is_found_while_another_upload_waits() {
        let source = MemoryPackSource::new();
        let zone = sapphire_synthetic_zone::SyntheticZone::SMALL;
        source.insert(&sapphire_zone::pack_name("synthetic"), zone.pack(Vec::new()).expect("a zone pack"));
        let mut content = content_over(source);
        // The character's mesh decodes and, with nothing to wait for, joins the upload queue.
        for _ in 0..100 {
            if content.server.cpu_resident(&content.character).is_some() {
                break;
            }
            content.server.wait(std::time::Duration::from_millis(100));
        }
        assert!(content.server.cpu_resident(&content.character).is_some(), "the character's mesh decoded");
        assert_eq!(content.server.state(&content.character), LoadState::Loading, "and waits for an uploader");

        let found = content.find_zone("synthetic").expect("the zone, with no uploader");
        assert!(content.read(&found).is_some(), "read on the CPU");
        assert_eq!(
            content.server.state(&content.character),
            LoadState::Loading,
            "still waiting for the frame's"
        );

        let mut uploaded = Vec::new();
        content.server.upload(|upload| {
            uploaded.push(upload.id());
            Ok(())
        });
        assert_eq!(uploaded, [CHARACTER], "the frame's uploader gets it");
        assert_eq!(content.server.state(&content.character), LoadState::Ready);
    }

    #[test]
    fn a_mobile_memory_warning_trims_only_unused_unpinned_assets() {
        for os in [Os::Ios, Os::Android] {
            check_memory_warning(os);
        }
    }

    fn check_memory_warning(os: Os) {
        const LEFT: AssetId = AssetId::from_bytes([0x72; 16]);
        const PINNED: AssetId = AssetId::from_bytes([0x73; 16]);
        let pack = |id| {
            PackAsset::encode(
                id,
                AssetKind::Material,
                Codec::Lz4,
                &material(CharacterSurface::Body).to_cooked().expect("cooked"),
                Vec::new(),
                3,
            )
            .expect("encoded")
        };
        let mut content = content_sharing(MemoryPackSource::new(), vec![pack(LEFT), pack(PINNED)]);
        let handle = content.server.load_with::<Material>(LEFT, LoadPriority::Normal).expect("loading");
        let pinned = content.server.load_with::<Material>(PINNED, LoadPriority::Normal).expect("loading");
        for _ in 0..100 {
            content.server.upload(|_| Ok(()));
            if content.server.state(&handle) == LoadState::Ready
                && content.server.state(&pinned) == LoadState::Ready
                && content.server.state(&content.character) == LoadState::Ready
            {
                break;
            }
            content.server.wait(std::time::Duration::from_millis(100));
        }
        assert_eq!(content.server.state(&handle), LoadState::Ready, "the material loaded");
        assert_eq!(content.server.state(&pinned), LoadState::Ready);
        content.server.pin(&pinned);
        drop(pinned);
        drop(handle);
        let held = content.stats();

        for os in [Os::MacOs, Os::Windows, Os::Linux] {
            assert_eq!(content.memory_warning(os), None, "{os:?}");
        }
        assert_eq!(content.stats().unloads, held.unloads, "nothing unloaded on desktop");

        let trim = content.memory_warning(os).expect("mobile trims");
        assert_eq!((trim.unloaded, trim.assets), (1, held.assets - 1), "{trim:?}");
        assert!(trim.resident_after < trim.resident_before, "{trim:?}");
        let pinned =
            content.server.load_with::<Material>(PINNED, LoadPriority::Normal).expect("still pinned");
        assert_eq!(content.server.state(&pinned), LoadState::Ready);
        content.server.unpin(&pinned);
        assert_eq!(content.server.state(&content.character), LoadState::Ready, "what's held stays");
    }
}

#[cfg(all(test, feature = "dev"))]
pub(crate) mod tests {
    use sapphire_anim::{ClipSource, Joint, JointTransform};
    use sapphire_assets::material::AnimeCharacterMaterial;
    use sapphire_assets::mesh::{
        Influences, MaterialSlot, PositionFormat, Skin, SkinBind, Submesh, VERTEX_COLOR_NEUTRAL, Vertex,
        VertexFlags, VertexInfluence, quantize_weights,
    };
    use sapphire_assets::pack::{Codec, PackAsset, write_pack};
    use sapphire_assets::rig::{HumanBone, HumanoidJoint};
    use sapphire_assets::texture::Swizzle;
    use sapphire_assets::{AssetKind, MemoryPackSource};
    use sapphire_math::{Mat4, Vec3};
    use sapphire_render::graph::{FrameGraph, GraphExecutor};
    use sapphire_render::{RenderSettings, SkinningStats};
    use sapphire_rhi::{GpuContextDesc, GpuInstance, GpuInstanceDesc, wgpu};

    use super::*;
    use crate::anim_graph::{GraphScript, GraphShow};
    use crate::bodies::GraphDriver;
    use crate::lookdev::Shot;
    use crate::scene::{LookDev, Scene};
    use crate::studio::StudioLayout;

    const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
    const SIDE: u32 = 32;

    fn triangle(x: f32) -> Mesh {
        let vertex = |position: [f32; 3]| Vertex {
            position,
            normal: [0.0, 0.0, 1.0],
            outline_normal: [0.0, 0.0, 1.0],
            uv: [0.0, 0.0],
            color: VERTEX_COLOR_NEUTRAL,
            flags: VertexFlags::NONE,
        };
        let swizzles = [Swizzle::IDENTITY; AnimeCharacterMaterial::TEXTURE_SLOTS.len()];
        let material =
            Material::from_document(&AnimeCharacterMaterial::default(), &swizzles).expect("a valid material");
        Mesh::from_vertices(
            &[vertex([x, 0.0, 0.0]), vertex([1.0, 0.0, 0.0]), vertex([0.0, 2.0, 0.0])],
            vec![0, 1, 2],
            vec![Submesh { first_index: 0, index_count: 3, material: 0 }],
            vec![MaterialSlot::embedded("skin", material)],
            PositionFormat::Unorm16,
        )
    }

    /// `bytes` as a pack holds them.
    fn packed(id: AssetId, kind: AssetKind, bytes: &[u8]) -> PackAsset {
        packed_with(id, kind, bytes, Vec::new())
    }

    /// `bytes` as a pack holds them, naming `dependencies`.
    fn packed_with(id: AssetId, kind: AssetKind, bytes: &[u8], dependencies: Vec<AssetId>) -> PackAsset {
        PackAsset::encode(id, kind, Codec::Lz4, bytes, dependencies, 3).expect("encoded")
    }

    /// The test character's skeleton.
    const SKELETON: AssetId = AssetId::from_bytes([0x5e; 16]);
    /// A clip for the character: its root swings 1.5 m from one side to the other over [`SWING_TICKS`].
    const SWING: AssetId = AssetId::from_bytes([0x5f; 16]);
    const SWING_TICKS: u16 = 30;
    /// A graph for the character that plays [`SWING`].
    const GRAPH: AssetId = AssetId::from_bytes([0x60; 16]);
    /// A cooked set of moves, as the graph show plays.
    const MOVES: AssetId = AssetId::from_bytes([0x61; 16]);
    /// A second clip, as [`SWING`], that a new version of the graph can play instead.
    const OTHER_SWING: AssetId = AssetId::from_bytes([0x62; 16]);
    /// Another rig's skeleton.
    const OTHER_RIG: AssetId = AssetId::from_bytes([0x63; 16]);
    /// [`SWING`], for another rig.
    const OTHER_RIGS_SWING: AssetId = AssetId::from_bytes([0x64; 16]);
    /// The test character's mesh.
    const MESH: AssetId = AssetId::from_bytes([0x5b; 16]);
    /// The test character's rig.
    const RIG: AssetId = AssetId::from_bytes([0x5c; 16]);
    /// The playable kind the test character draws as.
    const KIND: AssetId = AssetId::from_bytes([0x5d; 16]);
    /// A second playable kind, which draws with the same mesh, rig and graph as [`KIND`].
    const OTHER_KIND: AssetId = AssetId::from_bytes([0x5a; 16]);

    /// What draws the playable kind [`KIND`]: the test character, its rig and [`GRAPH`].
    fn look() -> PlayableLook {
        look_of(KIND)
    }

    /// What draws the playable kind `kind` with the test character, its rig and [`GRAPH`].
    fn look_of(kind: AssetId) -> PlayableLook {
        PlayableLook {
            kind,
            mesh: MESH,
            rig: RIG,
            graph: GRAPH,
            seed: 1,
            held: None,
            expression: Some((sapphire_assets::rig::ExpressionPreset::Relaxed, 0.35)),
            motion: None,
            looks: Vec::new(),
        }
    }

    /// A pack with the look-dev character, its first vertex at `x`, its rig and its skeleton: every
    /// required humanoid bone a joint of its own under the root, and `extra` joints more.
    fn pack(x: f32, extra: usize) -> Vec<u8> {
        pack_with_decay(x, extra, 5)
    }

    fn pack_with_decay(x: f32, extra: usize, decay: u32) -> Vec<u8> {
        pack_of(x, extra, decay, 0)
    }

    fn pack_of(x: f32, extra: usize, decay: u32, recovery: u32) -> Vec<u8> {
        pack_of_graph(x, extra, swing_graph(decay), SWING, recovery)
    }

    /// The first pack, with `graph` naming `clip`.
    fn pack_of_graph(x: f32, extra: usize, graph: GraphProgram, clip: AssetId, recovery: u32) -> Vec<u8> {
        write_pack(pack_assets(x, extra, graph, clip, recovery)).expect("a pack")
    }

    /// The test character's assets, with `extra` joints besides its own, its mesh and its graph, for a zone's
    /// crowd of it.
    pub(crate) fn crowd(extra: usize) -> (Vec<PackAsset>, AssetId, AssetId) {
        (pack_assets(0.0, extra, swing_graph(5), SWING, 0), MESH, GRAPH)
    }

    /// What [`pack_of_graph`] packs.
    fn pack_assets(
        x: f32,
        extra: usize,
        graph: GraphProgram,
        clip: AssetId,
        recovery: u32,
    ) -> Vec<PackAsset> {
        pack_assets_with_morphs(x, extra, graph, clip, recovery, 0)
    }

    fn pack_assets_with_morphs(
        x: f32,
        extra: usize,
        graph: GraphProgram,
        clip: AssetId,
        recovery: u32,
        morphs: usize,
    ) -> Vec<PackAsset> {
        let count = HumanBone::REQUIRED.len() + extra;
        let at = |joint: usize| [joint as f32 * 0.1, 1.0, 0.0];
        let joints: Vec<Joint> = (0..count)
            .map(|joint| Joint {
                name: format!("joint {joint}"),
                parent: (joint > 0).then_some(0),
                rest: JointTransform {
                    translation: if joint > 0 { [joint as f32 * 0.1, 0.0, 0.0] } else { at(0) },
                    ..JointTransform::IDENTITY
                },
            })
            .collect();
        let binds = (0..count)
            .map(|joint| SkinBind {
                joint: joint as u16,
                inverse_bind_matrix: Mat4::from_translation(-Vec3::from(at(joint))).to_cols_array_2d(),
            })
            .collect();
        let held = VertexInfluence { binds: [0; 4], weights: quantize_weights([1.0, 0.0, 0.0, 0.0]) };
        let mut mesh = triangle(x);
        mesh.skin = Some(Skin {
            skeleton: Some(SKELETON),
            joint_count: count as u32,
            binds,
            influences: Influences::pack(&[held; 3], count),
        });
        mesh.morph_targets = (0..morphs)
            .map(|index| sapphire_assets::mesh::MorphTarget {
                name: format!("shape {index}"),
                default_weight: 0.0,
                first_delta: index as u32,
                delta_count: 1,
            })
            .collect();
        mesh.morph_deltas = (0..morphs)
            .map(|_| sapphire_assets::mesh::MorphDelta::new(0, [0.0, 0.1, 0.0], [0.0; 3]))
            .collect();
        let mut playing = swing(count);
        playing.morph_target_count = morphs as u32;
        if morphs > 0 {
            let range = sapphire_assets::clip::WeightRange::enclosing([0.0, 1.0]);
            playing.weights =
                vec![sapphire_assets::clip::WeightTrack { target: 0, count: 2, first: 0, range }];
            playing.weight_ticks = vec![0, SWING_TICKS];
            playing.weight_keys = vec![range.encode(0.0), range.encode(1.0)];
        }
        let mut humanoid: Vec<_> = HumanBone::REQUIRED
            .iter()
            .enumerate()
            .map(|(joint, &bone)| HumanoidJoint { bone, joint: joint as u16 })
            .collect();
        humanoid.sort_by_key(|entry| entry.bone);
        let rig = CharacterRig {
            joint_count: count as u32,
            morph_target_count: morphs as u32,
            material_slot_count: 1,
            humanoid,
            ..CharacterRig::default()
        };
        vec![
            packed_with(MESH, AssetKind::Mesh, &mesh.to_cooked().expect("cooked"), vec![SKELETON]),
            packed(RIG, AssetKind::Rig, &rig.to_cooked().expect("cooked")),
            packed(SKELETON, AssetKind::Skeleton, &Skeleton::new(&joints).to_cooked().expect("cooked")),
            packed_with(SWING, AssetKind::Clip, &playing.to_cooked().expect("cooked"), vec![SKELETON]),
            packed_with(OTHER_SWING, AssetKind::Clip, &playing.to_cooked().expect("cooked"), vec![SKELETON]),
            packed_with(GRAPH, AssetKind::AnimGraph, &graph.to_cooked().expect("cooked"), vec![clip]),
            packed(MOVES, AssetKind::MoveSet, &show_moves(recovery).to_cooked().expect("cooked")),
            // A swing that binds to none of this character's joints.
            packed(
                OTHER_RIG,
                AssetKind::Skeleton,
                &Skeleton::new(&[Joint {
                    name: "not on this rig".to_owned(),
                    parent: None,
                    rest: JointTransform::IDENTITY,
                }])
                .to_cooked()
                .expect("cooked"),
            ),
            packed_with(
                OTHER_RIGS_SWING,
                AssetKind::Clip,
                &Clip { skeleton: Some(OTHER_RIG), ..swing(1) }.to_cooked().expect("cooked"),
                vec![OTHER_RIG],
            ),
        ]
    }

    /// The graph show's moves as a cook makes them, with `strike` so many ticks longer.
    fn show_moves(longer_by: u32) -> sapphire_moves::MoveSet {
        let text = include_str!("../../../content/lookdev/character/show.moves.ron");
        let mut document = sapphire_moves::MoveSetDocument::parse(text).expect("parses");
        document.moves[0].recovery += longer_by;
        document.compile().expect("compiles")
    }

    /// The swing's document, looping. Its decay is all that tells one version from another. Its source is
    /// the clip's own ID, so what a file of it resolves to is what a cook of it does.
    fn swing_document(decay: u32) -> String {
        format!(
            r#"(type: "sapphire::assets::AnimGraph", version: 1, data: (
                clips: [(name: "swing", source: "{SWING}")],
                locomotion: (
                    start: "ground",
                    states: [(name: "ground", plays: Clip(clip: "swing", looping: true))],
                ),
                combat: (decay: {decay}, exit: {decay}, moves: []),
            ))"#
        )
    }

    /// A graph document, read (of either version), with its clips' IDs derived and compiled as the cook
    /// compiles it ([`Target::COOKED`](sapphire_anim::Target::COOKED)): what a cooked `.sgraph` holds.
    fn cooked(text: &str) -> GraphProgram {
        let mut graph = sapphire_anim::AnimGraph::from_document(text).expect("a good document");
        graph.resolve(sapphire_assets::graph::clip_id);
        graph.compile_for(sapphire_anim::Target::COOKED).expect("it compiles")
    }

    /// The combat layer's decay, in ticks, of a program that has one.
    fn decay_of(graph: GraphProgram) -> u32 {
        graph.combat.map_or(0, |combat| u32::from(combat.decay))
    }

    /// [`swing_document`], as a cook makes it.
    fn swing_graph(decay: u32) -> GraphProgram {
        cooked(&swing_document(decay))
    }

    /// The root from 0.75 m to the character's right to 0.75 m to its left, a clip for `joints` joints.
    fn swing(joints: usize) -> Clip {
        let from = [-0.75, 1.0, 0.0];
        let to = [0.75, 1.0, 0.0];
        let range = sapphire_anim::VectorRange::enclosing([from, to]);
        Clip {
            name: "swing".into(),
            skeleton: Some(SKELETON),
            joint_count: joints as u32,
            rate: sapphire_assets::clip::DEFAULT_RATE,
            ticks: SWING_TICKS,
            translations: vec![sapphire_anim::VectorTrack { joint: 0, count: 2, first: 0, range }],
            vector_ticks: vec![0, SWING_TICKS],
            vector_keys: vec![range.encode(from), range.encode(to)],
            ..Clip::default()
        }
    }

    /// The look-dev stage over a pack in memory, run frame by frame as the app runs it.
    struct Stage {
        // Drop order: what lives on the GPU before the device.
        scene: Scene,
        content: Content,
        graph: GraphExecutor,
        renderer: Renderer,
        target: wgpu::Texture,
        gpu: GpuContext,
        source: Arc<MemoryPackSource>,
    }

    impl Stage {
        fn new() -> Self {
            Self::over_pack(pack(0.0, 0))
        }

        fn over_pack(pack: Vec<u8>) -> Self {
            Self::over_pack_with(pack, Self::in_town)
        }

        /// The mannequin's kind of scene: the character alone, with no rig, as `--stage` and `--rim-rig`
        /// draw it.
        fn mannequin_of(mesh: &Mesh) -> Self {
            let bytes = mesh.to_cooked().expect("cooked");
            let pack = write_pack(vec![packed(MESH, AssetKind::Mesh, &bytes)]).expect("a pack");
            Self::over_pack_with(pack, |_, _, _, mesh, bounds| Scene::with_character(mesh, bounds, false))
        }

        /// The look-dev stage around the character, held as the playable kind `kind`.
        fn held_as(kind: AssetId) -> Self {
            Self::over_pack_with(pack(0.0, 0), move |content, renderer, gpu, mesh, bounds| {
                Self::in_town_as(&look_of(kind), content, renderer, gpu, mesh, bounds)
            })
        }

        /// The look-dev stage around the character, held as [`KIND`].
        fn in_town(
            content: &mut Content,
            renderer: &mut Renderer,
            gpu: &GpuContext,
            mesh: MeshHandle,
            bounds: [[f32; 3]; 2],
        ) -> Scene {
            Self::in_town_as(&look(), content, renderer, gpu, mesh, bounds)
        }

        /// The look-dev stage around the character, held as the playable kind `look`.
        fn in_town_as(
            look: &PlayableLook,
            content: &mut Content,
            renderer: &mut Renderer,
            gpu: &GpuContext,
            mesh: MeshHandle,
            bounds: [[f32; 3]; 2],
        ) -> Scene {
            let (pose, figure) = lookdev::hold(content, look, renderer, gpu).expect("the character's pose");
            // What the town draws doesn't matter here.
            let bytes = triangle(0.0).to_cooked().expect("cooked");
            let plain = Mesh::read(&bytes).expect("a valid mesh");
            let materials = renderer.upload_embedded_materials(plain).expect("materials");
            let plain = renderer.upload_mesh(plain, &materials).expect("a mesh");
            let town = TownMeshes {
                plants: Plant::ALL.map(|_| plain),
                mountains: lookdev::MOUNTAINS.map(|_| plain),
            };
            let mut scene = Scene::with_character(mesh, bounds, false);
            scene.spawn_look_dev(Shot::Hero, LookDev { town, fog_cards: None, pose, figure });
            scene
        }

        fn over_pack_with(
            pack: Vec<u8>,
            scene: impl FnOnce(&mut Content, &mut Renderer, &GpuContext, MeshHandle, [[f32; 3]; 2]) -> Scene,
        ) -> Self {
            let source = Arc::new(MemoryPackSource::new());
            source.insert(PACK, pack);
            let live_packs = Arc::new(LivePacks::new(source.clone()));
            let budgets = AssetBudgets::UNLIMITED;
            let mut server = AssetServer::new(live_packs.clone(), budgets);
            server.mount_now(PACK).expect("the pack");
            let character = server.load_with(MESH, LoadPriority::Critical).expect("loading");
            let mut content = Content::over_server(server, MESH, character, SKY, live_packs);
            content.keep_character_mesh();
            let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
            let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
            let mut renderer = Renderer::new(&gpu, FORMAT, RenderSettings::default()).expect("renderer");
            let (mesh, bounds) = content.character(&mut renderer, &gpu).expect("the character");
            let scene = scene(&mut content, &mut renderer, &gpu, mesh, bounds);
            let target = gpu.device().create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            Self { scene, content, graph: GraphExecutor::new(), renderer, target, gpu, source }
        }

        /// One frame, as the app runs it: what the frame's loading uploaded, then extraction, and
        /// what the frame skins.
        fn frame(&mut self) -> SkinningStats {
            self.content.update(&mut self.renderer, &self.gpu);
            self.scene.follow_content(&mut self.content, &mut ());
            self.scene.step();
            self.scene.animate(&self.content, 1.0, &mut ());
            let packet = self.scene.frame_packet(1.0, Some((SIDE, SIDE)), &mut ());
            self.renderer.prepare(&self.gpu, packet);
            let stats = self.renderer.stats().skinning;
            let view = self.target.create_view(&Default::default());
            let mut graph = FrameGraph::new();
            let target = graph.import_texture("target", &view);
            self.renderer.record(&mut graph, target).expect("a view and a target");
            self.graph.execute(&self.gpu, graph).expect("a valid graph");
            self.scene.end_frame();
            stats
        }

        /// Plays the swing on the character, framed so its triangle is in view whichever way it swings.
        fn play_swing(&mut self) {
            self.content.load_clip(SWING, &mut self.renderer, &self.gpu).expect("the clip");
            self.scene.play_clip(lookdev::player(&self.content, KIND).expect("a player"));
            self.frame_on_character();
        }

        /// Plays the graph on the character, from a script that stands still.
        fn play_graph(&mut self) {
            self.content.load_graph(KIND, &mut self.renderer, &self.gpu).expect("the graph");
            let driver = lookdev::graph_driver(&self.content, KIND).expect("a driver");
            self.scene.play_graph(driver, GraphShow::new(GraphScript::Stand));
            self.frame_on_character();
        }

        /// Frames the character from the front, close enough for its triangle to fill much of the target.
        fn frame_on_character(&mut self) {
            *self.scene.camera_mut() =
                crate::orbit::OrbitCamera::framing([[-1.0, 0.0, -1.0], [1.0, 2.0, 1.0]]);
        }

        /// One frame as [`Self::frame`] draws it, without a fixed step, read back.
        fn pixels(&mut self) -> Vec<u8> {
            let target = self.gpu.device().create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let readback = crate::readback::Readback::new(&self.gpu, SIDE, SIDE);
            self.content.update(&mut self.renderer, &self.gpu);
            self.scene.follow_content(&mut self.content, &mut ());
            self.scene.animate(&self.content, 1.0, &mut ());
            let packet = self.scene.frame_packet(1.0, Some((SIDE, SIDE)), &mut ());
            self.renderer.prepare(&self.gpu, packet);
            let view = target.create_view(&Default::default());
            let mut graph = FrameGraph::new();
            let imported = graph.import_texture("target", &view);
            self.renderer.record(&mut graph, imported).expect("a view and a target");
            readback.record(&mut graph, imported);
            self.graph.execute(&self.gpu, graph).expect("a valid graph");
            self.scene.end_frame();
            readback.read(&self.gpu).expect("its pixels")
        }

        /// The pack re-cooked, as a watched file or a push hands it over.
        fn recook(&mut self, x: f32, extra: usize) {
            self.source.insert(PACK, pack(x, extra));
            self.content.remount(PACK).expect("the new pack");
        }

        /// The pack re-cooked with `extra` joints more and a graph of `decay`, with `late` still as the
        /// first pack has them, as a cook's pack lands in parts. Bytes that don't change make no new
        /// version, so what's late lands when a later pack brings it.
        fn recook_all_but(&mut self, late: &[AssetId], extra: usize, decay: u32) {
            let first = pack_assets(0.0, 0, swing_graph(5), SWING, 0);
            let mut assets = pack_assets(0.0, extra, swing_graph(decay), SWING, 0);
            assets.retain(|asset| !late.contains(&asset.id));
            assets.extend(first.into_iter().filter(|asset| late.contains(&asset.id)));
            self.source.insert(PACK, write_pack(assets).expect("a pack"));
            self.content.remount(PACK).expect("the new pack");
        }

        /// Frames until `landed` says so.
        fn frames_until(&mut self, landed: impl Fn(&Self) -> bool) {
            for _ in 0..10_000 {
                self.frame();
                if landed(self) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            panic!("it never landed");
        }

        /// How many joints the pose the character's graph plays has.
        fn joints(&self) -> usize {
            self.scene.graph_player().expect("playing").pose().joint_count()
        }

        /// The versions the character's mesh, rig and skeleton are at.
        fn versions(&self) -> (u32, u32, u32) {
            self.content.playable_versions(KIND).expect("a rig")
        }

        /// Frames until the character's mesh, rig and skeleton are at `versions`, and what the last
        /// skinned.
        fn until(&mut self, versions: (u32, u32, u32)) -> SkinningStats {
            for _ in 0..10_000 {
                let stats = self.frame();
                if self.versions() == versions {
                    return stats;
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            panic!("still at {:?}", self.versions());
        }
    }

    /// A preview over the stage's own mesh: the clip and a preset each drive a different target.
    fn model_pack(weight: f32) -> Vec<u8> {
        use sapphire_assets::clip::{PackedRotation, RotationTrack};
        use sapphire_assets::rig::{
            Expression, ExpressionOverride, ExpressionPreset, MaterialColor, MaterialColorBind,
            MorphTargetWeight,
        };

        let mut assets = pack_assets_with_morphs(0.0, 0, swing_graph(5), SWING, 0, 2);
        assets.retain(|asset| asset.id != SKELETON && asset.id != SWING);
        let count = HumanBone::REQUIRED.len();
        let mut joints: Vec<_> = (0..count)
            .map(|i| Joint {
                name: format!("joint {i}"),
                parent: (i > 0).then_some(0),
                rest: JointTransform::IDENTITY,
            })
            .collect();
        joints[1].name = "head".into();
        joints[1].rest.rotation = Quat::from_rotation_y(0.2).to_array();
        assets.push(packed(SKELETON, AssetKind::Skeleton, &Skeleton::new(&joints).to_cooked().unwrap()));
        let range = sapphire_assets::clip::WeightRange::enclosing([0.0, 1.0]);
        let clip = Clip {
            morph_target_count: 2,
            weights: vec![sapphire_assets::clip::WeightTrack { target: 0, count: 2, first: 0, range }],
            weight_ticks: vec![0, SWING_TICKS],
            weight_keys: vec![range.encode(0.0), range.encode(1.0)],
            rotations: vec![RotationTrack { joint: 1, count: 1, first: 0 }],
            rotation_ticks: vec![0],
            rotation_keys: vec![PackedRotation::encode(Quat::from_rotation_y(0.5).to_array())],
            ..swing(count)
        };
        assets.push(packed_with(SWING, AssetKind::Clip, &clip.to_cooked().unwrap(), vec![SKELETON]));
        let rig = CharacterRig {
            joint_count: count as u32,
            morph_target_count: 2,
            material_slot_count: 1,
            expressions: vec![Expression {
                name: "happy".into(),
                preset: Some(ExpressionPreset::Happy),
                binary: false,
                override_blink: ExpressionOverride::None,
                override_look_at: ExpressionOverride::None,
                override_mouth: ExpressionOverride::None,
                morph_targets: vec![MorphTargetWeight { target: 1, weight }],
                material_colors: vec![MaterialColorBind {
                    slot: 0,
                    color: MaterialColor::Base,
                    value: [1.0, 0.2, 0.3, 1.0],
                }],
                texture_transforms: Vec::new(),
            }],
            ..CharacterRig::default()
        };
        assets.push(packed(MESH.sub_asset("rig"), AssetKind::Rig, &rig.to_cooked().unwrap()));
        write_pack(assets).unwrap()
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn a_model_shares_the_mesh_but_samples_its_own_clip_and_expression() {
        use crate::bodies::RenderPose;
        use crate::extract::RenderMesh;
        use crate::lookdev::model::{self, Model};
        use sapphire_assets::rig::ExpressionPreset;

        let mut stage = Stage::over_pack_with(model_pack(1.0), |_, _, _, mesh, bounds| {
            Scene::with_character(mesh, bounds, false)
        });
        let request = Model { mesh: MESH, clip: Some(SWING), tick: 9, face: None };
        let clip = model::hold(&mut stage.content, &mut stage.renderer, &stage.gpu, request).unwrap();
        assert_eq!(Some(clip.mesh), stage.content.mesh_on_renderer(MESH));
        assert!((clip.pose.morph_weights()[0] - 0.3).abs() < 1e-4);
        assert_eq!(clip.pose.morph_weights()[1], 0.0);
        assert!(clip.figure.face.angle_between(Quat::from_rotation_y(0.3)) < 0.001);
        let request = Model { face: Some(ExpressionPreset::Happy), ..request };
        let happy = model::hold(&mut stage.content, &mut stage.renderer, &stage.gpu, request).unwrap();
        assert_eq!(happy.pose.morph_weights(), [clip.pose.morph_weights()[0], 1.0]);
        assert_eq!(happy.figure.binds.slots().len(), 1);
        assert_eq!(happy.pose.palette(), clip.pose.palette());
        model::spawn(&mut stage.scene, happy);
        let entity = stage.scene.preview_models[0];
        stage.source.insert(PACK, model_pack(0.25));
        assert_eq!(stage.content.remount(PACK).unwrap().changed, 1);
        stage.frames_until(|stage| {
            stage.scene.world().get::<RenderPose>(entity).unwrap().morph_weights()[1] == 0.25
        });
        let fresh = model::hold(&mut stage.content, &mut stage.renderer, &stage.gpu, request).unwrap();
        assert_eq!(stage.scene.world().get::<RenderPose>(entity), Some(&fresh.pose));
        assert_eq!(stage.frame().palette_bytes, 0, "the preview is still");

        let _previous = stage.content.renderer_rebuilt();
        let mut renderer = Renderer::new(&stage.gpu, FORMAT, RenderSettings::default()).unwrap();
        stage.content.character(&mut renderer, &stage.gpu).unwrap();
        model::upload(&mut stage.content, &mut renderer, &stage.gpu, request).unwrap();
        stage.scene.follow_models(&mut stage.content);
        let rebound = stage.scene.world().get::<RenderMesh>(entity).unwrap().0;
        assert_eq!(Some(rebound), stage.content.mesh_on_renderer(MESH));
        assert_eq!(stage.scene.world().get::<RenderPose>(entity), Some(&fresh.pose));
    }

    #[test]
    fn the_stock_fight_lock_covers_every_shared_part() {
        for part in [0, 1, 12] {
            let name = pack::part_name(PACK, part);
            assert!(
                matches!(check_stock_inputs(true, &name), Err(MountError::BoundToStockFight(held)) if held == name)
            );
            assert!(check_stock_inputs(false, &name).is_ok());
            assert!(check_stock_inputs(true, &pack::part_name("zone", part)).is_ok());
        }
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn a_mesh_replaced_in_place_is_posed_in_the_frame_that_replaces_it() {
        let mut stage = Stage::new();
        let posed = stage.frame();
        assert!(posed.palette_bytes > 0, "the character starts posed: {posed:?}");
        assert_eq!(stage.frame().palette_bytes, 0, "a held pose is sent once");
        assert!(!stage.content.take_meshes_replaced(), "nothing replaced yet");

        // The character's mesh alone changes, as a sidecar's LOD edit changes it.
        stage.recook(0.1, 0);
        let replaced = stage.until((1, 0, 0));
        // No frame draws the new mesh in its bind pose: this frame's skin is the held pose, not the
        // bind pose a new instance would start from.
        assert_eq!(replaced.ignored_poses, 0);
        assert_eq!(replaced.palette_bytes, posed.palette_bytes, "posed: {replaced:?}");
        let after = stage.frame();
        assert_eq!((after.skinned, after.palette_bytes), (0, 0), "and sent once");
    }

    /// The character is whichever playable kind it was held as, and everything that poses it finds it by that
    /// kind (M5 C7): held as a second kind, which draws with the same mesh, rig and graph, its graph loads,
    /// binds and plays by that kind, and nothing answers to the first, which was never held.
    #[test]
    #[ignore = "needs a GPU"]
    fn the_character_is_found_by_the_kind_it_was_held_as() {
        let mut stage = Stage::held_as(OTHER_KIND);
        assert_eq!(stage.content.character_kind(), Some(OTHER_KIND));
        assert_eq!(stage.content.character_look(), Some(&look_of(OTHER_KIND)));
        assert!(stage.content.playable(KIND).is_none(), "the first kind was never held");
        assert!(stage.content.load_graph(KIND, &mut stage.renderer, &stage.gpu).is_err(), "nor its graph");
        assert!(lookdev::player(&stage.content, KIND).is_err());
        assert!(stage.content.character_graph().is_err(), "no graph is loaded yet");

        stage
            .content
            .load_graph(OTHER_KIND, &mut stage.renderer, &stage.gpu)
            .expect("the second kind's graph");
        assert!(stage.content.graph_program_of(GraphKey::playable(KIND)).is_err(), "it's keyed by its kind");
        let graph = stage.content.graph_program_of(GraphKey::playable(OTHER_KIND)).expect("by its kind");
        assert_eq!(stage.content.character_graph().expect("the character's"), graph);
        assert!(
            stage.content.character_clips().clip(SWING).is_some(),
            "the character's clips are its kind's"
        );
        assert!(lookdev::graph_driver(&stage.content, KIND).is_err());
        let driver = lookdev::graph_driver(&stage.content, OTHER_KIND).expect("a driver by the second kind");
        stage.scene.play_graph(driver, GraphShow::new(GraphScript::Stand));
        stage.frame_on_character();
        let frame = stage.frame();
        assert!(stage.scene.anim_stats().evaluated > 0 && frame.palette_bytes > 0, "it plays: {frame:?}");
        assert_eq!(stage.joints(), HumanBone::REQUIRED.len());
        assert!(stage.content.playable_versions(KIND).is_none());
        assert!(stage.content.playable_versions(OTHER_KIND).is_some());
    }

    /// Exit test 2 (M5 Z2): the character's kept copy comes with its mesh's decode, off the frame's thread, when
    /// a new renderer (a lost device, a tier change) takes every asset again in play, and it is the copy the
    /// first upload made.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_new_renderer_takes_the_characters_copy_off_the_frames_thread() {
        use sapphire_core::frame_loads::{self, InPlay};

        let mut stage = Stage::new();
        let before = stage.content.character_mesh().cloned().expect("the character's copy");
        let start = frame_loads::loads();
        let in_play = InPlay::begin();
        let _previous = stage.content.renderer_rebuilt();
        let mut renderer = Renderer::new(&stage.gpu, FORMAT, RenderSettings::default()).expect("renderer");
        let mut frames = 0;
        while stage.content.mesh_on_renderer(MESH).is_none() {
            stage.content.update(&mut renderer, &stage.gpu);
            frames += 1;
            assert!(frames < 100_000, "it never came");
            std::thread::sleep(std::time::Duration::from_micros(100));
        }
        drop(in_play);
        let loads = frame_loads::loads();
        assert_eq!((loads.decodes, loads.builds), (start.decodes, start.builds), "{start:?} to {loads:?}");
        assert_eq!(stage.content.character_mesh(), Some(&before), "the same copy");
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn loading_a_second_graph_keeps_the_first_graphs_edit_pending() {
        let mut stage = Stage::new();
        stage.play_graph();
        let Stage { source, content, renderer, gpu, .. } = &mut stage;
        let before = content.graph_versions();
        source.insert(PACK, pack_with_decay(0.0, 0, 9));
        content.remount(PACK).unwrap();
        for _ in 0..1000 {
            content.update(renderer, gpu);
            if content.graph_versions() != before {
                break;
            }
            content.server.wait(std::time::Duration::from_millis(1));
        }
        assert_ne!(content.graph_versions(), before);
        content.load_graph_of(GraphKey::new("second"), None, GRAPH, renderer, gpu).unwrap();
        assert!(content.take_graph_changed());
        assert!(!content.take_graph_changed());
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn live_eye_binding_uses_the_owners_morph_targets() {
        use sapphire_assets::rig::{
            Expression, ExpressionOverride, ExpressionPreset, LookAt, LookAtKind, LookAtRange,
            MorphTargetWeight,
        };

        let up = Expression {
            name: ExpressionPreset::LookUp.name().to_owned(),
            preset: Some(ExpressionPreset::LookUp),
            binary: false,
            override_blink: ExpressionOverride::None,
            override_look_at: ExpressionOverride::None,
            override_mouth: ExpressionOverride::None,
            morph_targets: vec![MorphTargetWeight { target: 0, weight: 1.0 }],
            material_colors: Vec::new(),
            texture_transforms: Vec::new(),
        };
        let range = LookAtRange { input_max_degrees: 30.0, output_scale: 1.0 };
        let rig = CharacterRig {
            joint_count: HumanBone::REQUIRED.len() as u32,
            morph_target_count: 1,
            expressions: vec![up],
            look_at: Some(LookAt {
                kind: LookAtKind::Expression,
                offset_from_head: [0.0; 3],
                horizontal_inner: range,
                horizontal_outer: range,
                vertical_down: range,
                vertical_up: range,
            }),
            ..CharacterRig::default()
        };
        let mut assets = pack_assets(0.0, 0, swing_graph(5), SWING, 0);
        let mut mesh = pack_assets_with_morphs(0.0, 0, swing_graph(5), SWING, 0, 1).remove(0);
        mesh.id = SPRUNG_MESH;
        assets.push(mesh);
        assets.push(packed(SPRUNG_RIG, AssetKind::Rig, &rig.to_cooked().unwrap()));
        let mut stage = Stage::over_pack(write_pack(assets).unwrap());
        let Stage { content, renderer, gpu, .. } = &mut stage;
        let look = PlayableLook { mesh: SPRUNG_MESH, rig: SPRUNG_RIG, ..look_of(OTHER_KIND) };
        content.load_playable(&look, renderer, gpu).unwrap();
        let program = cooked(&format!(
            r#"(type: "sapphire::assets::AnimGraph", version: 2, data: (
            clips: [(name: "swing", source: "{SWING}")],
            machines: [(name: "motion", start: "idle", states: [(name: "idle", plays: Clip(clip: "swing", looping: true))])],
            layers: [(name: "motion", plays: Machine((machine: "motion")))],
            eyes: Some((reach: (10.0, 7.0), hold: (60, 80), speed: 200.0, blink_chance: 0.0))
        ))"#
        ));
        for kind in [KIND, OTHER_KIND] {
            content.load_graph(kind, renderer, gpu).unwrap();
            let direct = lookdev::graph_binding_of(content, kind, &program).is_ok();
            assert_eq!(direct, kind == OTHER_KIND);
            assert_eq!(content.never_fits(GraphKey::playable(kind), &program).is_none(), direct);
        }
    }

    /// Two kinds held at once, as a party of two kinds holds them (M5 C8), each answer only to their own kind:
    /// each its look, graph and versions, and the character draws as one until it's told the other, which is
    /// a new character for the scene once, and plays by the other's graph from then on.
    #[test]
    #[ignore = "needs a GPU"]
    fn two_kinds_held_at_once_each_answer_to_their_own() {
        let mut stage = Stage::held_as(KIND);
        stage
            .content
            .load_playable(&look_of(OTHER_KIND), &mut stage.renderer, &stage.gpu)
            .expect("the second");
        for kind in [KIND, OTHER_KIND] {
            assert_eq!(stage.content.playable(kind).map(|look| look.kind), Some(kind));
            assert!(stage.content.playable_versions(kind).is_some(), "{kind}");
            assert!(stage.content.playable_mesh_on_renderer(kind).is_some(), "{kind}");
            stage.content.load_graph(kind, &mut stage.renderer, &stage.gpu).expect("its graph");
            assert!(stage.content.graph_program_of(GraphKey::playable(kind)).is_ok(), "{kind}");
            assert!(lookdev::graph_driver(&stage.content, kind).is_ok(), "{kind}");
        }
        assert_eq!(stage.content.character_kind(), Some(KIND), "holding another doesn't draw as it");
        let driver = lookdev::graph_driver(&stage.content, KIND).expect("a driver");
        let partner = lookdev::graph_driver(&stage.content, KIND).expect("a driver");
        stage.scene.play_graph(driver, GraphShow::new(GraphScript::Stand));
        stage.scene.add_partner(partner).expect("in front of the character");
        stage.frame_on_character();
        stage.frame();
        assert_eq!(stage.scene.anim_stats().characters, 2);
        assert!(!stage.content.take_character_changed(), "settled");

        assert!(stage.content.draw_character_as(AssetId::from_bytes([0x59; 16])).is_err(), "never held");
        stage.content.draw_character_as(KIND).expect("the same");
        assert!(!stage.content.take_character_changed(), "the same kind is the same character");
        stage.content.draw_character_as(OTHER_KIND).expect("the other");
        assert_eq!(stage.content.character_kind(), Some(OTHER_KIND));
        assert_eq!(stage.content.character_look(), Some(&look_of(OTHER_KIND)));
        let graph = stage.content.graph_program_of(GraphKey::playable(OTHER_KIND)).expect("by its kind");
        assert_eq!(stage.content.character_graph().expect("the character's"), graph);
        // The scene takes the change on its next frame, and poses the character anew by the other's graph.
        let frame = stage.frame();
        assert!(!stage.content.take_character_changed(), "taken once");
        assert_eq!(stage.scene.anim_stats().characters, 1, "the partner was of the first kind");
        assert!(stage.scene.anim_stats().evaluated > 0 && frame.palette_bytes > 0, "it plays: {frame:?}");
        assert_eq!(stage.joints(), HumanBone::REQUIRED.len());
    }

    /// The second kind of [`sprung_pack`]: its own mesh, rig, skeleton, clip and graph.
    const SPRUNG_KIND: AssetId = AssetId::from_bytes([0x67; 16]);
    const SPRUNG_MESH: AssetId = AssetId::from_bytes([0x68; 16]);
    const SPRUNG_RIG: AssetId = AssetId::from_bytes([0x69; 16]);
    const SPRUNG_SKELETON: AssetId = AssetId::from_bytes([0x6a; 16]);
    const SPRUNG_SWING: AssetId = AssetId::from_bytes([0x6b; 16]);
    const SPRUNG_GRAPH: AssetId = AssetId::from_bytes([0x6c; 16]);
    /// The joints in the chain hanging from [`KIND`]'s root, and from [`SPRUNG_KIND`]'s.
    const CHAINS: [usize; 2] = [3, 6];
    /// Where each kind's chain hangs from, in its root's space, and how far apart its joints hang below that.
    const CHAIN_ANCHOR: Vec3 = Vec3::new(0.0, 0.5, 0.0);
    const CHAIN_LINK: f32 = 0.1;
    /// How far round [`CHAIN_ANCHOR`] a kind's chains hang when it has several ([`sprung_kind`]).
    const SHEET_RADIUS: f32 = 0.15;

    /// What draws [`SPRUNG_KIND`].
    fn sprung_look() -> PlayableLook {
        PlayableLook {
            mesh: SPRUNG_MESH,
            rig: SPRUNG_RIG,
            graph: SPRUNG_GRAPH,
            seed: 2,
            ..look_of(SPRUNG_KIND)
        }
    }

    /// A pack of two playable kinds on skeletons of their own, each with springs (M5 C8), as the heroine and
    /// Aster are: [`KIND`] on the test character's IDs, its chain [`CHAINS`]`[0]` joints long, and
    /// [`SPRUNG_KIND`] on its own, its chain [`CHAINS`]`[1]` long; and the graph show's moves.
    fn sprung_pack() -> Vec<u8> {
        write_pack(sprung_assets()).expect("a pack")
    }

    /// What [`sprung_pack`] packs.
    fn sprung_assets() -> Vec<PackAsset> {
        let mut assets = sprung_kind([MESH, RIG, SKELETON, SWING, GRAPH], CHAINS[0], 1);
        assets.extend(sprung_kind(
            [SPRUNG_MESH, SPRUNG_RIG, SPRUNG_SKELETON, SPRUNG_SWING, SPRUNG_GRAPH],
            CHAINS[1],
            1,
        ));
        assets.push(packed(MOVES, AssetKind::MoveSet, &show_moves(0).to_cooked().expect("cooked")));
        assets
    }

    /// A kind's mesh, rig, skeleton, swing and graph playing it, by `ids` in that order: every required
    /// humanoid bone a joint of its own under the root, as [`pack`]'s, then `chains` chains of `chain` joints
    /// each hanging from the root, a spring each: one hangs at [`CHAIN_ANCHOR`], named `chain`, and more hang
    /// round it on a ring of [`SHEET_RADIUS`], named `chain 0` onward, as a skirt's do.
    fn sprung_kind(
        [mesh_id, rig_id, skeleton_id, clip_id, graph_id]: [AssetId; 5],
        chain: usize,
        chains: usize,
    ) -> Vec<PackAsset> {
        let bones = HumanBone::REQUIRED.len();
        let count = bones + chain * chains;
        let root = Vec3::new(0.0, 1.0, 0.0);
        let mut joints: Vec<Joint> = (0..bones)
            .map(|joint| Joint {
                name: format!("joint {joint}"),
                parent: (joint > 0).then_some(0),
                rest: JointTransform {
                    translation: if joint > 0 { [joint as f32 * 0.1, 0.0, 0.0] } else { root.to_array() },
                    ..JointTransform::IDENTITY
                },
            })
            .collect();
        let mut model: Vec<Vec3> = (0..bones).map(|joint| root + Vec3::X * (joint as f32 * 0.1)).collect();
        for strand in 0..chains {
            let turn = std::f32::consts::TAU * strand as f32 / chains as f32;
            let ring =
                if chains == 1 { Vec3::ZERO } else { Vec3::new(turn.sin(), 0.0, turn.cos()) * SHEET_RADIUS };
            for link in 0..chain {
                let first = bones + strand * chain;
                let (parent, translation) = if link == 0 {
                    (0, CHAIN_ANCHOR + ring)
                } else {
                    (first + link - 1, -Vec3::Y * CHAIN_LINK)
                };
                let name = if chains == 1 {
                    format!("chain {link}")
                } else {
                    format!("chain {strand} joint {link}")
                };
                joints.push(Joint {
                    name,
                    parent: Some(parent as u16),
                    rest: JointTransform { translation: translation.to_array(), ..JointTransform::IDENTITY },
                });
                model.push(model[parent] + translation);
            }
        }
        let binds = model
            .iter()
            .enumerate()
            .map(|(joint, at)| SkinBind {
                joint: joint as u16,
                inverse_bind_matrix: Mat4::from_translation(-*at).to_cols_array_2d(),
            })
            .collect();
        let held = VertexInfluence { binds: [0; 4], weights: quantize_weights([1.0, 0.0, 0.0, 0.0]) };
        let mut mesh = triangle(0.0);
        mesh.skin = Some(Skin {
            skeleton: Some(skeleton_id),
            joint_count: count as u32,
            binds,
            influences: Influences::pack(&[held; 3], count),
        });
        let mut humanoid: Vec<_> = HumanBone::REQUIRED
            .iter()
            .enumerate()
            .map(|(joint, &bone)| HumanoidJoint { bone, joint: joint as u16 })
            .collect();
        humanoid.sort_by_key(|entry| entry.bone);
        let springs = (0..chains)
            .map(|strand| {
                let first = bones + strand * chain;
                sapphire_assets::rig::Spring {
                    name: if chains == 1 { "chain".to_owned() } else { format!("chain {strand}") },
                    joints: (first..first + chain)
                        .map(|joint| sapphire_assets::rig::SpringJoint {
                            joint: joint as u16,
                            hit_radius: 0.02,
                            stiffness: 1.0,
                            gravity_power: 1.0,
                            gravity_dir: [0.0, -1.0, 0.0],
                            drag_force: 0.4,
                        })
                        .collect(),
                    tip: sapphire_assets::rig::SpringTip::Joint,
                    collider_groups: Vec::new(),
                    center: None,
                }
            })
            .collect();
        let rig = CharacterRig {
            joint_count: count as u32,
            material_slot_count: 1,
            humanoid,
            springs,
            ..CharacterRig::default()
        };
        let clip = Clip { skeleton: Some(skeleton_id), ..swing(count) };
        let document = swing_document(5).replace(&SWING.to_string(), &clip_id.to_string());
        let graph = cooked(&document);
        vec![
            packed_with(mesh_id, AssetKind::Mesh, &mesh.to_cooked().expect("cooked"), vec![skeleton_id]),
            packed(rig_id, AssetKind::Rig, &rig.to_cooked().expect("cooked")),
            packed(skeleton_id, AssetKind::Skeleton, &Skeleton::new(&joints).to_cooked().expect("cooked")),
            packed_with(clip_id, AssetKind::Clip, &clip.to_cooked().expect("cooked"), vec![skeleton_id]),
            packed_with(graph_id, AssetKind::AnimGraph, &graph.to_cooked().expect("cooked"), vec![clip_id]),
        ]
    }

    /// Where the character's chain hangs in its root's space, joint by joint, as its pose last had it: the
    /// chain's joints are the last `chain` of the pose's.
    fn chain_from_root(stage: &Stage, chain: usize) -> Vec<Vec3> {
        let model = stage.scene.graph_player().expect("playing").pose().model();
        let root = model[0].inverse();
        model[model.len() - chain..]
            .iter()
            .map(|joint| root.transform_point3(joint.translation.into()))
            .collect()
    }

    /// The demonstration ground of `--ik on` stands the whole stage on it: the water twin's floor is it too.
    #[test]
    #[ignore = "needs a GPU"]
    fn starting_ik_stands_the_stage_on_its_ground() {
        use sapphire_zone::water::Floor;

        let mut stage = Stage::new();
        stage.content.load_clip(SWING, &mut stage.renderer, &stage.gpu).expect("the clip");
        let player = lookdev::player(&stage.content, KIND).expect("a player");
        let from = Vec3::new(0.0, 1.0, 0.0);
        let floor = |stage: &Stage| Floor::below(&stage.scene.water_floor(), from.x, from.y, from.z, 2.0);
        assert_eq!(floor(&stage), None, "no ground yet");
        let block = MeshHandle::from_raw(0);
        let options = crate::ik::IkOptions::default();
        stage.scene.start_ik(&options, block, &stage.content, player.pose_to_fit()).expect("IK");
        assert_eq!(floor(&stage), Some(0.0), "the ground its feet stand on");
        assert_eq!(stage.scene.ground().floor_below(from, 2.0), Some(0.0));
    }

    /// A party's swap between two kinds on skeletons of their own, both with springs, back and forth (M5 C8),
    /// as between the heroine and Aster: each swap makes the character's springs and IK again for the new
    /// skeleton, with nothing of the old one's joints, and they come up settled on the pose, with no motion
    /// carried over, so the chain hangs as the pose has it on the swap's frame, then swings from there. What
    /// the kind it left fitted for its springs is kept for its return, rather than fitted again on that frame.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_swap_between_two_kinds_with_springs_makes_them_again_settled() {
        let mut stage = Stage::over_pack(sprung_pack());
        stage
            .content
            .load_playable(&sprung_look(), &mut stage.renderer, &stage.gpu)
            .expect("the second kind");
        for kind in [KIND, SPRUNG_KIND] {
            stage.content.load_graph(kind, &mut stage.renderer, &stage.gpu).expect("its graph");
        }
        let driver = lookdev::graph_driver(&stage.content, KIND).expect("a driver");
        assert!(driver.has_springs(), "the first kind has springs");
        stage.scene.stand_on(&crate::ik::IkGround::Flat.world());
        let ik = stage.scene.ik_on(None, &stage.content, driver.pose_to_fit()).expect("IK");
        stage.scene.play_graph(driver.with_ik(ik), GraphShow::new(GraphScript::Stand));
        stage.frame_on_character();
        let swung = |stage: &mut Stage, frames: usize| {
            let mut substeps = 0;
            for _ in 0..frames {
                stage.frame();
                substeps += stage.scene.anim_stats().spring_substeps;
            }
            substeps
        };
        assert!(swung(&mut stage, 30) > 0, "the first kind's springs run");

        let bones = HumanBone::REQUIRED.len();
        for (kind, chain, left) in
            [(SPRUNG_KIND, CHAINS[1], KIND), (KIND, CHAINS[0], SPRUNG_KIND), (SPRUNG_KIND, CHAINS[1], KIND)]
        {
            stage.content.draw_character_as(kind).expect("held");
            let mesh = stage.content.playable_mesh_on_renderer(kind).expect("its mesh");
            stage.scene.set_character_mesh(mesh);
            stage.frame();

            let world = stage.scene.world();
            let driver = world.get::<GraphDriver>(stage.scene.character()).expect("a graph plays");
            assert_eq!(driver.kind(), Some(kind), "made for the kind drawn");
            assert!(driver.has_springs() && driver.has_ik(), "springs and IK made again for {kind}");
            assert_eq!(stage.joints(), bones + chain, "its own skeleton's joints");
            let stats = stage.scene.anim_stats();
            assert_eq!(
                (stats.springs, stats.spring_substeps),
                (1, 0),
                "they settle on the swap's frame: {stats:?}"
            );
            for (link, at) in chain_from_root(&stage, chain).into_iter().enumerate() {
                let rest = CHAIN_ANCHOR - Vec3::Y * (CHAIN_LINK * link as f32);
                assert!(
                    at.is_finite() && at.distance(rest) < 1e-3,
                    "link {link} of {kind} hangs at {at}, not {rest}"
                );
            }
            let held = stage.content.held_playable(left).expect("held");
            assert!(held.fit.as_ref().is_some_and(|kept| kept.fit.is_none()), "{left}'s fit (none) is kept");
            assert!(stage.content.held_playable(kind).expect("held").fit.is_none(), "{kind}'s was taken");

            assert!(swung(&mut stage, 30) > 0, "{kind}'s springs run on");
            let chain_now = chain_from_root(&stage, chain);
            assert!(chain_now.iter().all(|at| at.is_finite() && at.length() < 1.5), "{chain_now:?}");
        }
    }

    /// A third kind for [`cloth_pack`]: [`CLOTH_CHAINS`] chains round its hips, which its own motion
    /// [`CLOTH_MOTION`] wears as one closed sheet (M5 C4).
    const CLOTH_KIND: AssetId = AssetId::from_bytes([0x70; 16]);
    const CLOTH_MESH: AssetId = AssetId::from_bytes([0x71; 16]);
    const CLOTH_RIG: AssetId = AssetId::from_bytes([0x72; 16]);
    const CLOTH_SKELETON: AssetId = AssetId::from_bytes([0x73; 16]);
    const CLOTH_SWING: AssetId = AssetId::from_bytes([0x74; 16]);
    const CLOTH_GRAPH: AssetId = AssetId::from_bytes([0x75; 16]);
    const CLOTH_MOTION: AssetId = AssetId::from_bytes([0x76; 16]);
    /// How many chains [`CLOTH_KIND`] has, and how many joints each.
    const CLOTH_CHAINS: (usize, usize) = (6, 3);

    /// What draws [`CLOTH_KIND`], with its own motion.
    fn cloth_look() -> PlayableLook {
        PlayableLook {
            mesh: CLOTH_MESH,
            rig: CLOTH_RIG,
            graph: CLOTH_GRAPH,
            seed: 3,
            motion: Some(CLOTH_MOTION),
            ..look_of(CLOTH_KIND)
        }
    }

    /// [`CLOTH_KIND`]'s motion: the shipped springs and IK, and its chains as one closed sheet if `sheet`.
    fn cloth_motion(sheet: bool) -> sapphire_anim::CharacterMotion {
        let chains = (0..CLOTH_CHAINS.0).map(|strand| format!("chain {strand}")).collect();
        let cloth = sheet.then_some(sapphire_anim::ClothSheet {
            chains,
            closed: true,
            lateral_compliance: 1e-6,
            bend_compliance: 1e-4,
        });
        sapphire_anim::CharacterMotion {
            cloth: cloth.into_iter().collect(),
            ..sapphire_anim::CharacterMotion::shipped().clone()
        }
    }

    /// [`sprung_pack`]'s kinds and [`CLOTH_KIND`], its motion wearing a sheet if `sheet`.
    fn cloth_pack(sheet: bool) -> Vec<u8> {
        let mut assets = sprung_assets();
        assets.extend(sprung_kind(
            [CLOTH_MESH, CLOTH_RIG, CLOTH_SKELETON, CLOTH_SWING, CLOTH_GRAPH],
            CLOTH_CHAINS.1,
            CLOTH_CHAINS.0,
        ));
        let motion = cloth_motion(sheet).to_cooked().expect("cooked");
        assets.push(packed(CLOTH_MOTION, AssetKind::Motion, &motion));
        write_pack(assets).expect("a pack")
    }

    impl Stage {
        /// The character's springs, under the graph it plays.
        fn springs(&self) -> &sapphire_anim::SpringBones {
            let driver =
                self.scene.world().get::<GraphDriver>(self.scene.character()).expect("a graph plays");
            driver.springs().expect("springs")
        }

        /// Puts the eye `distance` meters from the middle of the character's body, which is what a tier's
        /// distances measure.
        fn eye_at(&mut self, distance: f32) {
            let world = self.scene.world();
            let character = self.scene.character();
            let figure = world.get::<scene::Figure>(character).expect("a figure");
            let transform = world.get::<crate::extract::RenderTransform>(character).expect("placed");
            let middle = transform.0.transform_point3((figure.head + figure.feet) * 0.5);
            // `OrbitCamera::framing` stands 2.6 bounding radii from the bounds' middle.
            let half = distance / 2.6 / 3.0_f32.sqrt();
            let bounds = [(middle - Vec3::splat(half)).to_array(), (middle + Vec3::splat(half)).to_array()];
            *self.scene.camera_mut() = crate::orbit::OrbitCamera::framing(bounds);
        }

        /// Where the character's joints are after a frame, in its root's space, and the farthest any moved
        /// from `before`.
        fn moved(&mut self, before: &[Vec3]) -> (Vec<Vec3>, f32) {
            self.frame();
            let model = self.scene.graph_player().expect("playing").pose().model();
            let root = model[0].inverse();
            let now: Vec<Vec3> =
                model.iter().map(|joint| root.transform_point3(joint.translation.into())).collect();
            let most = now.iter().zip(before).map(|(now, was)| now.distance(*was)).fold(0.0, f32::max);
            (now, most)
        }
    }

    /// A game's tier change in place (`Stage::take_tier_change`, at a pause or a wipe) takes the whole motion tier with
    /// the renderer's (M6 V9, `Scene::set_motion_tier`): the springs' quality and the ragdolls' cap move, beside the
    /// world's effects' row and ambient motes, where before only the sandbox's window moved them. And the show hears
    /// how the new tier's zones stream, as a load's do (M6 Z3; before, only a load's did): between a tier that draws
    /// far cells as proxies (Desktop-High here, set in the test, as J7b's sitting may set it) and one that doesn't, the
    /// zones a trip brings from then on stream the new tier's way.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_games_tier_change_takes_the_motion_tier_and_the_zones_streaming() {
        use sapphire_assets::material::SkyMaterial;
        use sapphire_core::target::FormFactor;
        use sapphire_render::quality::{
            DeviceProfile, GpuTable, Quality, QualitySettings, TierId, TierTable,
        };

        use crate::animate::spring_quality;
        use crate::ragdolls::ragdoll_cap;

        // The first pack, with a plain sky, which a stage loads as it's made.
        let swizzles = [Swizzle::IDENTITY; SkyMaterial::TEXTURE_SLOTS.len()];
        let sky = Material::from_document(&SkyMaterial::default(), &swizzles).expect("a sky");
        let sky = sky.to_cooked().expect("cooked");
        let mut assets = pack_assets(0.0, 0, swing_graph(5), SWING, 0);
        assets.push(packed(SKY, AssetKind::Material, &sky));
        let source = Arc::new(MemoryPackSource::new());
        source.insert(PACK, write_pack(assets).expect("a pack"));
        let live_packs = Arc::new(LivePacks::new(source.clone()));
        let mut server = AssetServer::new(live_packs.clone(), AssetBudgets::UNLIMITED);
        server.mount_now(PACK).expect("the pack");
        let character = server.load_with(MESH, LoadPriority::Critical).expect("loading");
        let content = Content::over_server(server, MESH, character, SKY, live_packs);
        let gpu = crate::headless_gpu().expect("a device");
        let profile = DeviceProfile::new(FormFactor::Desktop, gpu.caps(), 16_384);
        let pinned = |tier| QualitySettings { tier: Some(tier), ..QualitySettings::default() };
        // Desktop-High's far line at 200 m, the first tier's culling in the shipped table: every shipped tier's is 0.
        let culling = "culling: (distance: 6000, least_pixels: 1.0, least_texels: 1.0)";
        let far = "culling: (distance: 6000, least_pixels: 1.0, least_texels: 1.0, far_proxies: 200.0)";
        let tiers = include_str!("../../sapphire_render/tiers.ron").replacen(culling, far, 1);
        let tiers = TierTable::from_ron(&tiers).expect("the tiers");
        let quality = Quality::new(tiers, &GpuTable::shipped(), &profile, pinned(TierId::DesktopHigh));
        let desc = crate::StageDesc {
            format: FORMAT,
            settings: quality.render_settings(),
            quality,
            character: MESH,
            sky: SKY,
            keep_character_mesh: false,
            uploads: None,
            material_overrides: MaterialOverrides::default(),
            skinned: false,
            prewarm_packs: false,
            first_zone: None,
            first_weather: None,
            inventory_without: None,
            warm_load: false,
        };
        /// What a show heard of a tier change.
        #[derive(Default)]
        struct Heard(Option<(TierId, StreamSettings)>);
        impl crate::SceneShow for Heard {
            fn place_props(
                &mut self,
                _: f32,
                _: Option<AssetId>,
                _: &mut sapphire_ground::Placing<'_>,
            ) -> bool {
                false
            }

            fn tier_changed(&mut self, _: &mut Scene, tier: TierId, streaming: StreamSettings) {
                self.0 = Some((tier, streaming));
            }
        }
        let stage = crate::Stage::new_with_content(gpu, desc, content).expect("a stage");
        let mut stage = stage.with_show(Heard::default());
        let start = TierId::DesktopHigh;
        let stood = scene::stream_settings(start, stage.renderer.settings());
        assert!(stood.proxies, "Desktop-High's zones stream their proxies here");
        assert_eq!(stage.scene.spring_quality(), spring_quality(start));
        assert_eq!(stage.scene.ragdoll_slots_mut().cap(), ragdoll_cap(start));
        let to = TierId::MobileLow;
        stage.quality.set_settings(pinned(to));
        let mut took = None;
        for _ in 0..3_000 {
            stage.prepare_tier_change();
            took = stage.take_tier_change();
            if took.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(took, Some(to), "the tier's renderer built and taken");
        assert_ne!(spring_quality(to), spring_quality(start));
        assert_ne!(ragdoll_cap(to), ragdoll_cap(start));
        assert_eq!(stage.scene.spring_quality(), spring_quality(to), "the springs' quality moved");
        assert_eq!(stage.scene.ragdoll_slots_mut().cap(), ragdoll_cap(to), "the ragdolls' cap moved");
        let (heard, streaming) = stage.show.0.expect("the show heard of it");
        assert_eq!(heard, to);
        assert_eq!(streaming, scene::stream_settings(to, stage.renderer.settings()), "the new tier's");
        assert!(!streaming.proxies && streaming != stood, "a phone's, with no proxies: {streaming:?}");
    }

    /// A kind whose document names a motion of its own wears that motion's cloth through the stage (M5 C4):
    /// a swap to it makes its springs with the sheet, settled; each tier gives the sheet its iterations, and
    /// none past the tier's distance for cloth, coming back a tenth nearer; the switch either way moves no
    /// joint further than twice what a frame's swing does; a new version of the motion is taken up in place,
    /// by the same springs; and a swap to a kind with none leaves its springs without.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_kind_wears_its_own_motions_cloth_by_the_tier_and_the_distance() {
        use sapphire_render::quality::TierId;

        let mut stage = Stage::over_pack(cloth_pack(true));
        stage.content.load_playable(&cloth_look(), &mut stage.renderer, &stage.gpu).expect("the cloth kind");
        assert_eq!(stage.content.character_motion_of(CLOTH_KIND), &cloth_motion(true));
        assert_eq!(
            stage.content.character_motion_of(KIND),
            stage.content.character_motion(),
            "none of its own"
        );
        for kind in [KIND, CLOTH_KIND] {
            stage.content.load_graph(kind, &mut stage.renderer, &stage.gpu).expect("its graph");
        }
        let driver = lookdev::graph_driver(&stage.content, KIND).expect("a driver");
        stage.scene.play_graph(driver, GraphShow::new(GraphScript::Stand));
        stage.frame_on_character();
        stage.frame();
        assert_eq!(stage.springs().cloth_iterations(), None, "the first kind wears no cloth");

        stage.content.draw_character_as(CLOTH_KIND).expect("held");
        let mesh = stage.content.playable_mesh_on_renderer(CLOTH_KIND).expect("its mesh");
        stage.scene.set_character_mesh(mesh);
        stage.frame();
        let stats = stage.scene.anim_stats();
        assert_eq!((stats.springs, stats.spring_substeps), (1, 0), "settled on the swap's frame: {stats:?}");
        assert_eq!(stage.springs().cloth_iterations(), Some(4), "Desktop-High's");
        let mut substeps = 0;
        for _ in 0..30 {
            stage.frame();
            substeps += stage.scene.anim_stats().spring_substeps;
        }
        assert!(substeps > 0, "its springs run");
        let strain = stage.springs().cloth_strain();
        assert!(strain < 0.01, "the sheet holds its pose's widths: {strain}");

        // Each tier's iterations, near the camera.
        for (tier, iterations) in [
            (TierId::DesktopLow, 2),
            (TierId::MobileHigh, 2),
            (TierId::MobileLow, 1),
            (TierId::DesktopHigh, 4),
        ] {
            stage.scene.set_motion_tier(tier);
            stage.frame();
            assert_eq!(stage.springs().cloth_iterations(), Some(iterations), "{tier:?}");
        }

        // A frame with no fixed step, as on a frozen clock, moves nothing of the sheet, to the bit; and a
        // steady frame of it allocates nothing.
        let animate = |stage: &mut Stage, step: bool| {
            if step {
                stage.scene.step();
            }
            stage.scene.animate(&stage.content, 1.0, &mut ());
            stage.scene.end_frame();
        };
        animate(&mut stage, true);
        let model = |stage: &Stage| stage.scene.graph_player().expect("playing").pose().model().to_vec();
        let before = model(&stage);
        animate(&mut stage, false);
        assert_eq!(model(&stage), before, "a frozen clock holds every bit");
        let ((), counts) = sapphire_core::alloc::count_in_scope(|| {
            for _ in 0..30 {
                animate(&mut stage, true);
            }
        });
        if sapphire_core::alloc::PER_THREAD_COUNTS {
            assert_eq!(counts.allocations, 0, "{counts:?}");
        }

        // Desktop-High's cloth solves to 20 m and its springs to 40: past 20 the links drop and the sheet's
        // chains swing on as springs; they come back inside 18 m, not between.
        let (mut joints, _) = stage.moved(&[]);
        let mut swing = 0.0_f32;
        for _ in 0..10 {
            let (now, most) = stage.moved(&joints);
            (joints, swing) = (now, swing.max(most));
        }
        let bound = swing.max(1e-3) * 2.0;
        for (distance, iterations) in [(5.0, 4), (19.0, 4), (25.0, 0), (19.0, 0), (17.0, 4), (5.0, 4)] {
            stage.eye_at(distance);
            let (now, most) = stage.moved(&joints);
            joints = now;
            assert_eq!(stage.springs().cloth_iterations(), Some(iterations), "at {distance} m");
            assert!(stage.scene.anim_stats().spring_substeps > 0, "its springs run at {distance} m");
            assert!(most <= bound, "no joint jumps at {distance} m: {most} m, a frame's swing {swing} m");
        }

        // A new version of its motion, with no sheet, is taken up by the same springs, in place.
        let before: *const sapphire_anim::SpringBones = stage.springs();
        stage.source.insert(PACK, cloth_pack(false));
        stage.content.remount(PACK).expect("the new pack");
        stage.frames_until(|stage| stage.content.character_motion_of(CLOTH_KIND).cloth.is_empty());
        assert_eq!(stage.springs().cloth_iterations(), None, "its sheet is off");
        assert!(std::ptr::eq(before, stage.springs()), "the same springs");
        let (now, most) = stage.moved(&joints);
        joints = now;
        assert!(most <= bound, "no joint jumps as the sheet goes: {most} m");
        // And back, as an author saving the section again would.
        stage.source.insert(PACK, cloth_pack(true));
        stage.content.remount(PACK).expect("the new pack");
        stage.frames_until(|stage| !stage.content.character_motion_of(CLOTH_KIND).cloth.is_empty());
        assert_eq!(stage.springs().cloth_iterations(), Some(4), "its sheet is on again");
        let (_, most) = stage.moved(&joints);
        assert!(most <= bound, "no joint jumps as the sheet comes back: {most} m");

        stage.content.draw_character_as(KIND).expect("held");
        let mesh = stage.content.playable_mesh_on_renderer(KIND).expect("its mesh");
        stage.scene.set_character_mesh(mesh);
        stage.frame();
        assert_eq!(stage.springs().cloth_iterations(), None, "the first kind wears none");
    }

    /// What a load leaves for after its screen (M4 C7, a fighter's fade) warms off the frame while frames go on,
    /// none of which builds any of it or waits for it, and it's said to be warming until it's built and taken in.
    #[test]
    #[ignore = "needs a GPU"]
    fn what_a_load_leaves_warms_off_the_frame_and_says_so() {
        let mut stage = Stage::new();
        stage.frame();
        let before = stage.renderer.stats().pipelines;
        assert!(!stage.content.warms_after_load(), "nothing was left");
        stage.content.warm_after_load(PipelineInventory { fades: true, ..PipelineInventory::default() });
        assert!(stage.content.warms_after_load(), "from when it's asked, before any frame asks the renderer");
        let mut frames = 0;
        while stage.content.warms_after_load() {
            assert!(frames < 100_000, "never built");
            stage.frame();
            frames += 1;
        }
        let after = stage.renderer.stats().pipelines;
        assert!(after.warmed_off_frame > before.warmed_off_frame, "the fades built: {before:?} {after:?}");
        let hitches = |stats: sapphire_render::PipelineStats| {
            (stats.first_use_builds, stats.frame_thread_builds, stats.frame_waits)
        };
        assert_eq!(hitches(after), hitches(before), "no frame built or waited for any of it");
    }

    /// The test kind's second look (M6 W19): its one slot in a cut-out material, which draws through
    /// pipelines of its own.
    const LOOK: AssetId = AssetId::from_bytes([0x77; 16]);
    const LOOK_MATERIAL: AssetId = AssetId::from_bytes([0x78; 16]);
    /// A third look that attaches a part (M6 W19b): [`PART`] on joint [`PART_JOINT`], at [`part_socket`].
    const PARTS: AssetId = AssetId::from_bytes([0x79; 16]);
    /// A static mesh in a cut-out material, which draws through pipelines nothing else in the pack does.
    const PART: AssetId = AssetId::from_bytes([0x7a; 16]);
    /// A look that attaches [`PART`] on a joint the test character's skeleton lacks.
    const ASTRAY: AssetId = AssetId::from_bytes([0x7b; 16]);
    /// The joint [`PARTS`] holds [`PART`] on: a child of the root, which the swing moves.
    const PART_JOINT: u16 = 2;

    /// Where [`PARTS`] holds [`PART`] in its joint's space: turned a quarter about Y, and off to the side.
    fn part_socket() -> ([f32; 3], [f32; 4]) {
        let turn = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        ([0.1, 0.25, -0.05], turn.to_array())
    }

    /// [`pack`] with [`LOOK`], its pipeline keys declared, as the packer declares them, or not.
    fn pack_with_look(declared: bool) -> Vec<u8> {
        pack_with_look_on(declared, PART_JOINT)
    }

    /// [`pack_with_look`], its look with a part ([`PARTS`]) holding that part on `joint`.
    fn pack_with_look_on(declared: bool, joint: u16) -> Vec<u8> {
        let swizzles = [Swizzle::IDENTITY; AnimeCharacterMaterial::TEXTURE_SLOTS.len()];
        let document = AnimeCharacterMaterial {
            base_color: [0.2, 0.3, 0.9, 1.0],
            alpha: sapphire_assets::material::AlphaMode::Mask { cutoff: 0.5 },
            ..AnimeCharacterMaterial::default()
        };
        let material = Material::from_document(&document, &swizzles).expect("a valid material").to_cooked();
        let material = material.expect("cooked");
        let variant = Variant {
            base: MESH,
            materials: vec![sapphire_assets::variant::VariantMaterial { slot: 0, material: LOOK_MATERIAL }],
            hidden: Vec::new(),
            attached: Vec::new(),
        };
        let variant = variant.to_cooked().expect("cooked");
        let mut assets = pack_assets(0.0, 0, swing_graph(5), SWING, 0);
        let mut look = packed_with(LOOK, AssetKind::Variant, &variant, vec![MESH, LOOK_MATERIAL]);
        if declared {
            // As the packer declares it: `of_variant` over the base as this pack holds it.
            let base = write_pack(pack_assets(0.0, 0, swing_graph(5), SWING, 0)).expect("a pack");
            let base = pack::PackReader::new(&base).expect("a pack").read(MESH).expect("its mesh");
            let base = Mesh::read(&base).expect("a mesh");
            let archived = Material::read(&material).expect("a material");
            let slot = (archived.family, archived.flags(), archived.reads_reflection());
            let read = Variant::read(&variant).expect("a variant");
            look.pipeline_keys =
                sapphire_assets::PipelineKey::of_variant(read, base, |_| Some(slot)).expect("its material");
            assert_eq!(look.pipeline_keys[0].format, PositionFormat::Float32, "a skinned base draws floats");
        }
        let wearing = |joint| {
            let (offset, rotation) = part_socket();
            let part = sapphire_assets::variant::VariantPart { mesh: PART, joint, offset, rotation };
            let parts =
                Variant { base: MESH, materials: Vec::new(), hidden: Vec::new(), attached: vec![part] };
            parts.to_cooked().expect("cooked")
        };
        let mut part = triangle(0.0);
        let swizzles = [Swizzle::IDENTITY; AnimeCharacterMaterial::TEXTURE_SLOTS.len()];
        let cut_out = Material::from_document(&document, &swizzles).expect("a valid material");
        part.materials = vec![MaterialSlot::embedded("part", cut_out)];
        let part = part.to_cooked().expect("cooked");
        let mut part_asset = packed(PART, AssetKind::Mesh, &part);
        if declared {
            // As the packer declares every mesh's: `of_mesh`, a static mesh drawing its own positions.
            let read = Mesh::read(&part).expect("a mesh");
            part_asset.pipeline_keys =
                sapphire_assets::PipelineKey::of_mesh(read, |_| None).expect("embedded");
            assert_eq!(part_asset.pipeline_keys[0].format, PositionFormat::Unorm16, "a static part's own");
        }
        assets.push(packed(LOOK_MATERIAL, AssetKind::Material, &material));
        assets.push(look);
        assets.push(part_asset);
        assets.push(packed_with(PARTS, AssetKind::Variant, &wearing(joint), vec![MESH, PART]));
        assets.push(packed_with(ASTRAY, AssetKind::Variant, &wearing(999), vec![MESH, PART]));
        write_pack(assets).expect("a pack")
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn an_already_uploaded_mesh_can_be_kept_until_it_unloads() {
        let mut assets = pack_assets(0.0, 0, swing_graph(5), SWING, 0);
        assets.push(packed(PART, AssetKind::Mesh, &triangle(0.0).to_cooked().unwrap()));
        let mut stage = Stage::over_pack(write_pack(assets).unwrap());
        let Stage { content, renderer, gpu, .. } = &mut stage;
        let handle = content.hold::<Mesh>(PART, renderer, gpu).unwrap();
        assert!(content.mesh_copy(PART).is_none());
        content.keep_mesh_copy(PART);
        assert!(content.mesh_copy(PART).is_some());
        drop(handle);
        content.server.update();
        assert!(content.server.unload(PART));
        for unloaded in content.server.take_unloaded() {
            content.gpu.unload(unloaded);
        }
        assert!(content.mesh_copy(PART).is_none());
        let _again = content.hold::<Mesh>(PART, renderer, gpu).unwrap();
        assert!(content.mesh_copy(PART).is_some());
    }

    /// What's unloaded while another renderer is tried, and asked for again there, is another asset under its ID: the
    /// renderer kept gives back its copy of the last one, though the new one doesn't load.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_renderer_kept_after_a_trial_gives_back_what_was_loaded_anew_during_it() {
        use sapphire_assets::mesh::SlotMaterial;
        let mut assets: Vec<PackAsset> = split_texture_assets(&[10, 20, 30], 1);
        assets.retain(|asset| asset.id != MESH);
        let mut part = triangle(0.0);
        part.materials[0].material = SlotMaterial::Asset(SPLIT_MATERIAL);
        let part = part.to_cooked().expect("cooked");
        assets.push(packed_with(PART, AssetKind::Mesh, &part, vec![SPLIT_MATERIAL]));
        assets.push(packed(MESH, AssetKind::Mesh, &triangle(0.0).to_cooked().expect("cooked")));
        let mut stage =
            Stage::over_pack_with(write_pack(assets).expect("a pack"), |_, _, _, mesh, bounds| {
                Scene::with_character(mesh, bounds, false)
            });
        stage.frame();
        let without = (stage.renderer.stats().meshes, stage.renderer.stats().materials);
        let Stage { content, renderer, gpu, .. } = &mut stage;
        let part = content.hold::<Mesh>(PART, renderer, gpu).expect("loads");
        assert!(content.texture_bytes() > 0);

        let kept = content.renderer_rebuilt();
        let mut trial = Renderer::new(gpu, FORMAT, RenderSettings::default()).expect("renderer");
        content.server.finish(&part, |upload| content.gpu.upload(upload, &mut trial, gpu)).expect("loads");
        drop(part);
        content.trim();
        assert!(!content.is_resident(PART) && !content.is_resident(SPLIT));
        let part = content.server.load::<Mesh>(PART).expect("its pack holds it");
        content.server.finish(&part, |_| Err("out of memory".into())).expect_err("refused");
        assert!(content.is_resident(PART) && content.is_resident(SPLIT));

        content.keep_renderer(kept);
        assert_eq!(content.texture_bytes(), 0);
        for _ in 0..8 {
            stage.frame();
            // The material goes once the GPU is done with the last frame that read it.
            stage.gpu.device().poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        }
        let stats = stage.renderer.stats();
        assert_eq!((stats.meshes, stats.materials), without, "{stats:?}");
        // Loaded at last, it's all there again.
        let Stage { content, renderer, gpu, .. } = &mut stage;
        let _part = content.hold::<Mesh>(PART, renderer, gpu).expect("loads");
        assert!(content.texture_bytes() > 0 && content.mesh_on_renderer(PART).is_some());
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn a_cast_can_poll_for_a_mesh_copy_without_another_upload() {
        use sapphire_core::frame_loads::{self, InPlay};

        let mut assets = pack_assets(0.0, 0, swing_graph(5), SWING, 0);
        let cooked = triangle(0.0).to_cooked().unwrap();
        assets.push(packed(PART, AssetKind::Mesh, &cooked));
        let mut stage = Stage::over_pack(write_pack(assets).unwrap());
        let Stage { content, renderer, gpu, .. } = &mut stage;
        let _held = content.hold::<Mesh>(PART, renderer, gpu).unwrap();
        let uploaded = content.mesh_on_renderer(PART).unwrap();
        assert!(content.mesh_copy(PART).is_none());
        let mut pending = None;
        let start = frame_loads::loads();
        let in_play = InPlay::begin();
        content.register_mesh_copy(PART);
        while !content.finish_mesh_copy(PART, &mut pending, false).unwrap() {
            std::thread::yield_now();
        }
        drop(in_play);
        let loads = frame_loads::loads();
        assert_eq!((loads.decodes, loads.builds), (start.decodes, start.builds));
        assert_eq!(content.mesh_on_renderer(PART), Some(uploaded));
        assert_eq!(content.mesh_copy(PART), Some(&Mesh::from_cooked(&cooked).unwrap()));
    }

    /// A kind's other look, worn after the load, is the only one resident beside its own mesh, and builds no
    /// pipeline when the packs declared its keys, which a load prewarms; undeclared, the switch builds. So with a
    /// look that attaches a part (M6 W19b), whose mesh's keys a pack declares as it does any mesh's; a look whose
    /// part is on a joint the kind lacks is refused, naming both.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_look_worn_after_the_load_builds_nothing_its_packs_declared() {
        for declared in [false, true] {
            let looked = PlayableLook { looks: vec![LOOK, PARTS, ASTRAY], ..look() };
            let mut stage =
                Stage::over_pack_with(pack_with_look(declared), |content, renderer, gpu, mesh, bounds| {
                    Stage::in_town_as(&looked, content, renderer, gpu, mesh, bounds)
                });
            let keys = stage.content.pipeline_inventory();
            assert_eq!(
                keys.meshes.len(),
                2 * usize::from(declared),
                "the look's and the part's: {:?}",
                keys.meshes
            );
            stage.renderer.prewarm(&keys);
            stage.frame();
            assert!(!stage.content.server.is_resident(LOOK), "only the look worn is loaded");
            let own = stage.content.playable_mesh_on_renderer(KIND).expect("its own mesh");
            let before = stage.renderer.stats().pipelines.first_use_builds;

            stage.content.wear(KIND, Some(LOOK), &mut stage.renderer, &stage.gpu).expect("its look");
            assert_eq!(stage.content.worn(KIND), Some(LOOK));
            let worn = stage.content.playable_mesh_on_renderer(KIND).expect("the look's mesh");
            assert_ne!(worn, own);
            stage.scene.set_character_mesh(worn);
            stage.frame();
            let built = stage.renderer.stats().pipelines.first_use_builds - before;
            if declared {
                assert_eq!(built, 0, "declared, wearing it builds nothing");
            } else {
                assert!(built > 0, "undeclared, its cut-out pipelines are a first use");
            }
            assert!(stage.content.server.is_resident(LOOK));
            let unknown = stage.content.wear(KIND, Some(MESH), &mut stage.renderer, &stage.gpu);
            assert!(unknown.is_err(), "a look the kind doesn't list");
            assert_eq!(stage.content.worn(KIND), Some(LOOK), "and it wears what it wore");

            let mut invalid = look();
            invalid.held = Some(crate::playable::HeldWeapon {
                mesh: PART,
                joint: "absent".into(),
                socket: Mat4::IDENTITY,
            });
            let error = stage.content.load_playable(&invalid, &mut stage.renderer, &stage.gpu).unwrap_err();
            assert!(error.to_string().contains("absent"), "{error}");
            assert_eq!(stage.content.playable(KIND), Some(&looked));
            assert_eq!(stage.content.worn(KIND), Some(LOOK));
            assert_eq!(stage.content.playable_mesh_on_renderer(KIND), Some(worn));

            // A look with a part: its part's static pipelines are its own, declared as a mesh's.
            let before = stage.renderer.stats().pipelines.first_use_builds;
            stage
                .content
                .wear(KIND, Some(PARTS), &mut stage.renderer, &stage.gpu)
                .expect("the look with a part");
            let with_part = stage.content.playable_mesh_on_renderer(KIND).expect("the look's mesh");
            stage.scene.set_character_mesh(with_part);
            stage.frame();
            assert_eq!(stage.scene.worn_parts().len(), 1, "its part is held");
            let built = stage.renderer.stats().pipelines.first_use_builds - before;
            if declared {
                assert_eq!(built, 0, "declared, wearing a part builds nothing");
            } else {
                assert!(built > 0, "undeclared, the part's cut-out pipelines are a first use");
            }
            assert!(!stage.content.server.is_resident(LOOK), "the look it wore is let go");

            let astray = stage.content.wear(KIND, Some(ASTRAY), &mut stage.renderer, &stage.gpu);
            let error = astray.expect_err("a part on a joint the kind lacks").to_string();
            assert!(error.contains("`attached[0]`") && error.contains("joint 999"), "names both: {error}");
            assert!(error.contains(&PART.to_string()), "and the part's mesh: {error}");
            assert_eq!(stage.content.worn(KIND), Some(PARTS), "and it wears what it wore");
            assert!(!stage.content.server.is_resident(ASTRAY), "the refused look goes");
            assert!(stage.content.server.is_resident(PART), "and not the part the worn look holds");
            stage.frame();
            assert_eq!(stage.scene.worn_parts().len(), 1, "its part is still held");

            // Its own again: the look goes, with its part.
            stage.content.wear(KIND, None, &mut stage.renderer, &stage.gpu).expect("its own");
            assert_eq!(stage.content.playable_mesh_on_renderer(KIND), Some(own));
            stage.scene.set_character_mesh(own);
            stage.frame();
            assert!(!stage.content.server.is_resident(LOOK), "the looks it wore are let go");
            assert!(!stage.content.server.is_resident(LOOK_MATERIAL));
            assert!(!stage.content.gpu.mesh_materials.contains_key(&worn), "nor its materials' entry");
            assert!(!stage.content.server.is_resident(PARTS) && !stage.content.server.is_resident(PART));
            assert_eq!(stage.content.mesh_on_renderer(PART), None, "the part's mesh is let go");
            assert!(stage.content.parts_of(with_part).is_empty(), "and the look's parts");
            assert_eq!(stage.scene.worn_parts().len(), 0, "the scene holds none");
        }
    }

    /// A part on a joint past the kind's skeleton is refused naming it and its joint (M6 W19b); one on its last
    /// joint isn't.
    #[test]
    fn a_part_is_held_to_its_kinds_joints() {
        let on = |joint| {
            let part = sapphire_assets::variant::VariantPart {
                mesh: PART,
                joint,
                offset: [0.0; 3],
                rotation: [0.0, 0.0, 0.0, 1.0],
            };
            Variant { base: MESH, materials: Vec::new(), hidden: Vec::new(), attached: vec![part, part] }
                .to_cooked()
                .expect("cooked")
        };
        let last = on(51);
        assert_eq!(parts_on_joints(Variant::read(&last).expect("a variant"), 52), Ok(()));
        let past = on(52);
        let error = parts_on_joints(Variant::read(&past).expect("a variant"), 52).expect_err("past it");
        assert_eq!(
            error,
            format!(
                "its part `attached[0]` (mesh {PART}) is on joint 52, which the kind's skeleton of 52 joints lacks"
            )
        );
    }

    /// A worn look's part (M6 W19b) is held on its joint: where the held pose has it, then each frame of a clip at
    /// the joint as the clip poses it times its socket, drawn by the frame; and it goes with the look.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_worn_part_follows_its_joint_and_goes_with_its_look() {
        use crate::extract::{RenderMesh, RenderTransform};
        let looked = PlayableLook { looks: vec![PARTS], ..look() };
        let mut stage =
            Stage::over_pack_with(pack_with_look(true), |content, renderer, gpu, mesh, bounds| {
                Stage::in_town_as(&looked, content, renderer, gpu, mesh, bounds)
            });
        stage.frame();
        assert_eq!(stage.scene.worn_parts().len(), 0, "its own look attaches nothing");
        let instances = stage.renderer.stats().instances;
        let own = stage.content.playable_mesh_on_renderer(KIND).expect("its own mesh");
        stage.content.wear(KIND, Some(PARTS), &mut stage.renderer, &stage.gpu).expect("the look with a part");
        let worn = stage.content.playable_mesh_on_renderer(KIND).expect("the look's mesh");
        stage.scene.set_character_mesh(worn);
        let part_mesh = stage.content.mesh_on_renderer(PART).expect("the part's mesh");
        let (offset, rotation) = part_socket();
        let socket = Mat4::from_rotation_translation(Quat::from_array(rotation), Vec3::from_array(offset));
        let joint = usize::from(PART_JOINT);
        let drawn = |stage: &Stage| {
            let item = *stage.scene.worn_parts().next().expect("its part");
            let world = stage.scene.world();
            assert_eq!(world.get::<RenderMesh>(item.entity).map(|mesh| mesh.0), Some(part_mesh));
            assert_eq!(item.grip, scene::Grip::Joint(joint));
            assert!(item.socket.abs_diff_eq(socket, 1e-6), "{:?}", item.socket);
            let place = |entity| world.get::<RenderTransform>(entity).expect("placed").0;
            (item, place(stage.scene.character()), place(item.entity))
        };

        // Held still, where its held pose has the joint: the root at (0, 1, 0), the joint 0.2 m along X, turned as
        // the held pose turns it.
        stage.frame();
        let (item, character, part) = drawn(&stage);
        assert_eq!(stage.renderer.stats().instances, instances + 1, "the renderer draws it");
        let held = lookdev::held_joints(&stage.content, KIND).expect("its held pose")[joint];
        assert_eq!(item.rest, held);
        assert!(held.w_axis.truncate().abs_diff_eq(Vec3::new(0.2, 1.0, 0.0), 1e-5), "{held:?}");
        assert!(part.abs_diff_eq(character * held * socket, 1e-5), "{part:?}");

        // Over the swing, at the joint as the clip poses it, every frame; and the frame draws it there.
        stage.play_swing();
        let (mut least, mut most) = (f32::MAX, f32::MIN);
        for _ in 0..SWING_TICKS {
            stage.frame();
            let (_, character, part) = drawn(&stage);
            let (world, frame) = (stage.scene.world(), stage.scene.finished().expect("a frame posed"));
            let at = |joint| frame.joint(world, stage.scene.character(), joint);
            let (posed, root) = (at(joint).expect("the joint"), at(0).expect("the root"));
            assert!(posed.abs_diff_eq(root * Mat4::from_translation(Vec3::X * 0.2), 1e-5), "its own joint");
            assert!(part.abs_diff_eq(character * posed * socket, 1e-5), "{part:?} {posed:?}");
            let x = part.w_axis.x;
            (least, most) = (least.min(x), most.max(x));
        }
        assert!(most - least > 1.0, "it swings with its joint: {least} to {most}");

        // Its own look again: the part goes from the scene and the renderer, with the look.
        stage.content.wear(KIND, None, &mut stage.renderer, &stage.gpu).expect("its own");
        stage.scene.set_character_mesh(own);
        stage.frame();
        assert_eq!(stage.scene.worn_parts().len(), 0, "the scene holds none");
        assert!(stage.scene.world().get_entity(item.entity).is_err(), "its entity is gone");
        assert_eq!(stage.renderer.stats().instances, instances, "and the renderer's instance");
        assert_eq!(stage.content.mesh_on_renderer(PART), None, "its mesh is let go");
        assert!(!stage.content.server.is_resident(PART));
    }

    /// A worn look's new version (hot reload, M6 W19b), its part moved to another joint, frees the mesh the
    /// character drew: the character draws the new one and holds its part, on every frame, with no frame between.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_worn_looks_new_version_keeps_its_part_drawn() {
        use crate::extract::{RenderMesh, RenderTransform};
        let looked = PlayableLook { looks: vec![PARTS], ..look() };
        let mut stage =
            Stage::over_pack_with(pack_with_look(true), |content, renderer, gpu, mesh, bounds| {
                Stage::in_town_as(&looked, content, renderer, gpu, mesh, bounds)
            });
        stage.frame();
        stage.content.wear(KIND, Some(PARTS), &mut stage.renderer, &stage.gpu).expect("the look with a part");
        let old = stage.content.playable_mesh_on_renderer(KIND).expect("the look's mesh");
        stage.scene.set_character_mesh(old);
        stage.frame();
        let grip = |stage: &Stage| stage.scene.worn_parts().next().map(|item| item.grip);
        assert_eq!(grip(&stage), Some(scene::Grip::Joint(usize::from(PART_JOINT))));
        let instances = stage.renderer.stats().instances;

        // Its author moves the part to joint 1 and saves: drawn on every frame until the new version lands.
        stage.source.insert(PACK, pack_with_look_on(true, 1));
        stage.content.remount(PACK).expect("the new pack");
        stage.frames_until(|stage| {
            assert_eq!(stage.scene.worn_parts().len(), 1, "its part, drawn throughout");
            stage.content.playable_mesh_on_renderer(KIND) != Some(old)
        });
        let new = stage.content.playable_mesh_on_renderer(KIND).expect("its new mesh");
        for frame in 0..10 {
            if frame > 0 {
                stage.frame();
            }
            let world = stage.scene.world();
            let drawn = world.get::<RenderMesh>(stage.scene.character()).map(|mesh| mesh.0);
            assert_eq!(drawn, Some(new), "the character draws the new version, frame {frame}");
            assert_eq!(
                grip(&stage),
                Some(scene::Grip::Joint(1)),
                "its part, on its new joint, frame {frame}"
            );
            let item = *stage.scene.worn_parts().next().expect("its part");
            let part = stage.content.mesh_on_renderer(PART).expect("the part's mesh");
            assert_eq!(world.get::<RenderMesh>(item.entity).map(|mesh| mesh.0), Some(part));
            assert!(world.get::<RenderTransform>(item.entity).is_some(), "placed");
            assert_eq!(stage.renderer.stats().instances, instances, "the renderer draws it, frame {frame}");
        }
    }

    /// The first kind of [`sprung_pack`] with a look that hides `hidden`, its clip found by name as a cook's is:
    /// what a cut-in needs.
    fn pack_with_a_cutins_clip(hidden: &[u32]) -> Vec<u8> {
        let mut assets = sprung_kind([MESH, RIG, look().skeleton(), SWING, GRAPH], CHAINS[0], 1);
        assets.iter_mut().find(|asset| asset.id == SWING).expect("packed").name = Some("swing".to_owned());
        let variant =
            Variant { base: MESH, materials: Vec::new(), hidden: hidden.to_vec(), attached: Vec::new() };
        assets.push(packed_with(LOOK, AssetKind::Variant, &variant.to_cooked().expect("cooked"), vec![MESH]));
        write_pack(assets).expect("a pack")
    }

    /// A cut-in's stand draws its own copy of the character's mesh: a worn look's new version frees that mesh, and a
    /// new renderer never knew it, so the stand takes the new one each time. While the character draws as another
    /// kind, the stand keeps its own.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_cutins_stand_follows_its_mesh_through_a_reload_and_a_new_renderer() {
        use crate::extract::RenderMesh;
        let looked = PlayableLook { looks: vec![LOOK], ..look() };
        let mut stage =
            Stage::over_pack_with(pack_with_a_cutins_clip(&[]), |content, renderer, gpu, mesh, bounds| {
                Stage::in_town_as(&looked, content, renderer, gpu, mesh, bounds)
            });
        stage.content.wear(KIND, Some(LOOK), &mut stage.renderer, &stage.gpu).expect("the look");
        let old = stage.content.playable_mesh_on_renderer(KIND).expect("the look's mesh");
        stage.scene.set_character_mesh(old);
        stage.content.load_graph(KIND, &mut stage.renderer, &stage.gpu).expect("its graph");
        let mut cutin = sapphire_world::cutin::CutInLibrary::default_cutins()
            .find("ultimate", None)
            .expect("shipped")
            .clone();
        cutin.clip.name = "swing".into();
        let character = stage.scene.character();
        stage.scene.stand_cutin(&stage.content, character, KIND, &cutin).expect("the stand");
        let drawn = |stage: &Stage| {
            let stand = stage.scene.cutin_stand().expect("the stand");
            stage.scene.world().get::<RenderMesh>(stand).map(|mesh| mesh.0)
        };
        assert_eq!(drawn(&stage), Some(old));

        stage.source.insert(PACK, pack_with_a_cutins_clip(&[0]));
        stage.content.remount(PACK).expect("the new pack");
        stage.frames_until(|stage| stage.content.playable_mesh_on_renderer(KIND) != Some(old));
        assert_eq!(drawn(&stage), stage.content.playable_mesh_on_renderer(KIND), "the look's new version");

        let _previous = stage.content.renderer_rebuilt();
        let mut renderer = Renderer::new(&stage.gpu, FORMAT, RenderSettings::default()).expect("a renderer");
        stage.content.character(&mut renderer, &stage.gpu).expect("its mesh");
        for frame in 0.. {
            assert!(frame < 100_000, "the look never came");
            if stage.content.playable_mesh_on_renderer(KIND).is_some() {
                break;
            }
            stage.content.update(&mut renderer, &stage.gpu);
            std::thread::sleep(std::time::Duration::from_micros(100));
        }
        let new = stage.content.playable_mesh_on_renderer(KIND).expect("the look's mesh");
        let recolor = MeshHandle::from_raw(7);
        stage.scene.set_character_mesh(recolor);
        stage.scene.follow_cutin_mesh(&stage.content);
        assert_eq!(drawn(&stage), Some(recolor), "what the character draws on the new renderer");

        stage.content.character_kind = Some(OTHER_KIND);
        stage.scene.follow_cutin_mesh(&stage.content);
        assert_eq!(drawn(&stage), Some(new), "its own kind's, with another kind on the field");
    }

    /// The pause's wardrobe can change the look while a cut-in waits under it: the look taken off is freed, so the
    /// stand draws what the character now does. One in a party's recolor keeps that.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_cutins_stand_follows_a_change_of_look() {
        use crate::extract::RenderMesh;
        let looked = PlayableLook { looks: vec![LOOK], ..look() };
        let mut stage =
            Stage::over_pack_with(pack_with_a_cutins_clip(&[0]), |content, renderer, gpu, mesh, bounds| {
                Stage::in_town_as(&looked, content, renderer, gpu, mesh, bounds)
            });
        let own = stage.content.playable_mesh_on_renderer(KIND).expect("its own mesh");
        // As `crate::Stage::wear` does.
        let wear = |stage: &mut Stage, look| {
            let before = stage.content.playable_mesh_on_renderer(KIND);
            stage.content.wear(KIND, look, &mut stage.renderer, &stage.gpu).expect("the look");
            stage.scene.follow_wear(&stage.content, KIND, before);
            stage.content.playable_mesh_on_renderer(KIND).expect("its mesh")
        };
        let worn = wear(&mut stage, Some(LOOK));
        assert_ne!(worn, own);
        stage.content.load_graph(KIND, &mut stage.renderer, &stage.gpu).expect("its graph");
        let mut cutin = sapphire_world::cutin::CutInLibrary::default_cutins()
            .find("ultimate", None)
            .expect("shipped")
            .clone();
        cutin.clip.name = "swing".into();
        let character = stage.scene.character();
        let drawn = |stage: &Stage| {
            let mesh = |entity| stage.scene.world().get::<RenderMesh>(entity).expect("a mesh").0;
            (mesh(character), mesh(stage.scene.cutin_stand().expect("the stand")))
        };
        stage.scene.stand_cutin(&stage.content, character, KIND, &cutin).expect("the stand");
        assert_eq!(drawn(&stage), (worn, worn));
        assert_eq!(wear(&mut stage, None), own);
        assert_eq!(drawn(&stage), (own, own));

        let recolor = MeshHandle::from_raw(7);
        stage.scene.set_character_mesh(recolor);
        stage.scene.stand_cutin(&stage.content, character, KIND, &cutin).expect("the stand");
        let worn = wear(&mut stage, Some(LOOK));
        assert_eq!(drawn(&stage), (worn, recolor));
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn a_new_skeleton_holds_the_character_anew() {
        let mut stage = Stage::new();
        let joints = HumanBone::REQUIRED.len() as u32;
        let per_joint = stage.frame().palette_bytes / joints;
        assert!(per_joint > 0);
        stage.frame();

        // One joint more, in the character's mesh, rig and skeleton: the palette it was held with no longer
        // fits, whichever of them lands first.
        stage.recook(0.0, 1);
        let settled = stage.until((1, 1, 1));
        assert_eq!(settled.ignored_poses, 0, "{settled:?}");
        assert_eq!(settled.palette_bytes, (joints + 1) * per_joint, "the new palette: {settled:?}");
        assert_eq!(stage.frame().palette_bytes, 0, "held again");
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn animation_reload_publishes_matching_joint_and_morph_buffers() {
        use crate::bodies::RenderPose;
        for graph in [false, true] {
            for (extra, morphs) in [(1, 0), (0, 1)] {
                let mut stage = Stage::new();
                if graph {
                    stage.play_graph();
                } else {
                    stage.play_swing();
                }
                let initial = stage.frame();
                assert!(stage.scene.anim_stats().evaluated > 0 && initial.palette_bytes > 0);
                let joints = HumanBone::REQUIRED.len() + extra;
                let assets = pack_assets_with_morphs(0.0, extra, swing_graph(5), SWING, 0, morphs);
                stage.source.insert(PACK, write_pack(assets).expect("replacement pack"));
                stage.content.remount(PACK).expect("replacement remounted");
                let versions = (1, 1, u32::from(extra > 0));
                stage.frames_until(|stage| {
                    let matches = |clip: &ArchivedClip| {
                        clip.joint_count.to_native() as usize == joints
                            && clip.morph_target_count.to_native() as usize == morphs
                    };
                    stage.versions() == versions
                        && if graph {
                            stage.content.character_clips().clip(SWING).is_some_and(matches)
                        } else {
                            stage.content.clip().is_some_and(|(clip, _)| matches(clip))
                        }
                });
                let stats = stage.renderer.stats().skinning;
                assert_eq!(stats.ignored_poses, 0, "graph={graph} extra={extra} morphs={morphs}: {stats:?}");
                assert_eq!(
                    stats.palette_bytes as usize,
                    joints * 48,
                    "the first complete replacement is posed"
                );
                assert_eq!(
                    stage.scene.anim_stats().evaluated,
                    1,
                    "a successful replacement must keep evaluating"
                );
                let entity = stage.scene.character();
                let mut previous =
                    stage.scene.world().get::<RenderPose>(entity).expect("render pose").clone();
                assert_eq!((previous.palette().len(), previous.morph_weights().len()), (joints, morphs));
                for _ in 0..4 {
                    let stats = stage.frame();
                    assert_eq!(stats.ignored_poses, 0);
                    assert_eq!(stats.palette_bytes as usize, joints * 48);
                    assert_eq!(stage.scene.anim_stats().evaluated, 1);
                    let pose = stage.scene.world().get::<RenderPose>(entity).expect("render pose");
                    assert_ne!(pose.palette(), previous.palette(), "the clip continues moving after reload");
                    assert_eq!(pose.morph_weights().len(), morphs);
                    if morphs > 0 {
                        assert_ne!(
                            pose.morph_weights(),
                            previous.morph_weights(),
                            "morph motion continues too"
                        );
                    }
                    previous = pose.clone();
                    let figure = stage.scene.world().get::<scene::Figure>(entity).expect("figure");
                    let rig = stage
                        .scene
                        .world()
                        .get::<sapphire_world::light_rig::CharacterLightRig>(entity)
                        .expect("light rig");
                    assert_eq!(rig.head, figure.head);
                }
            }
        }
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn incomplete_animation_reload_keeps_the_published_pose_and_figure() {
        use crate::bodies::RenderPose;
        for graph in [false, true] {
            let mut stage = Stage::new();
            if graph {
                stage.play_graph();
            } else {
                stage.play_swing();
            }
            stage.frame();
            let entity = stage.scene.character();
            let pose = stage.scene.world().get::<RenderPose>(entity).expect("render pose").clone();
            let figure = *stage.scene.world().get::<scene::Figure>(entity).expect("figure");
            let default_figure = stage.scene.figure();
            let light_head = stage
                .scene
                .world()
                .get::<sapphire_world::light_rig::CharacterLightRig>(entity)
                .expect("light rig")
                .head;
            stage.recook_all_but(&[SWING, OTHER_SWING], 1, 5);
            // Drive the real frame's loading/follow-content prefix without advancing either
            // animation clock: a failed preparation itself must publish no component changes.
            let timer = Stopwatch::start();
            loop {
                stage.content.update(&mut stage.renderer, &stage.gpu);
                stage.scene.follow_content(&mut stage.content, &mut ());
                if stage.versions() == (1, 1, 1) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
                assert!(
                    timer.elapsed() < std::time::Duration::from_secs(30),
                    "replacement parts did not arrive"
                );
            }
            assert_eq!(stage.scene.world().get::<RenderPose>(entity), Some(&pose), "graph={graph}");
            assert_eq!(stage.scene.world().get::<scene::Figure>(entity), Some(&figure));
            assert_eq!(stage.scene.figure(), default_figure);
            assert_eq!(
                stage
                    .scene
                    .world()
                    .get::<sapphire_world::light_rig::CharacterLightRig>(entity)
                    .expect("light rig")
                    .head,
                light_head
            );
            let joints = if graph {
                stage.scene.graph_player().expect("driver").pose().joint_count()
            } else {
                stage.scene.world().get::<crate::bodies::ClipPlayer>(entity).expect("driver").joint_count()
            };
            assert_eq!(joints, HumanBone::REQUIRED.len(), "failed preparation keeps the prior driver");
        }
    }

    /// A new graph binds at once and takes effect at the next state's start (T2's seam), with the
    /// character drawn on every frame between. A state's start here is the swing's own: nothing in the
    /// script changes state, so the new graph waits.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_new_graph_waits_for_the_next_states_start() {
        let mut stage = Stage::new();
        stage.play_graph();
        for _ in 0..3 {
            stage.frame();
        }
        assert!(!stage.content.take_graph_changed(), "nothing's new");

        stage.source.insert(PACK, pack_with_decay(0.0, 0, 9));
        stage.content.remount(PACK).expect("the new pack");
        let mut waiting = false;
        for _ in 0..1000 {
            stage.frame();
            waiting = stage.scene.graph_player().expect("playing").has_replacement();
            if waiting {
                break;
            }
        }
        assert!(waiting, "the new version reached the character");
        let stats = stage.frame();
        assert_eq!(stats.ignored_poses, 0, "{stats:?}");
    }

    /// A new graph that plays another clip takes effect at the next state's start, and a character
    /// standing in its one state may not reach one for a long time. Until then the old graph goes on
    /// playing, which needs the clip it names: without it, it draws the rest pose.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_new_graph_naming_another_clip_leaves_the_old_one_its_clip() {
        let mut stage = Stage::new();
        stage.play_graph();
        for _ in 0..3 {
            stage.frame();
        }

        let mut other = swing_graph(5);
        other.clips.iter_mut().for_each(|clip| clip.id = OTHER_SWING);
        stage.source.insert(PACK, pack_of_graph(0.0, 0, other, OTHER_SWING, 0));
        stage.content.remount(PACK).expect("the new pack");
        let mut waiting = false;
        for _ in 0..1000 {
            stage.frame();
            waiting = stage.scene.graph_player().expect("playing").has_replacement();
            if waiting {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(waiting, "the new version reached the character");

        // Its root swings from one side to the other, and stands at x 0 in the rest pose.
        let mut furthest = 0.0f32;
        for _ in 0..SWING_TICKS {
            stage.frame();
            let root = stage.scene.graph_player().expect("playing").pose().model()[0].translation;
            furthest = furthest.max(root[0].abs());
        }
        assert!(stage.scene.graph_player().expect("playing").has_replacement(), "and it's still waiting");
        assert!(furthest > 0.5, "the character went on swinging: {furthest} m at most");
    }

    /// The mannequin's kind of character: a triangle in `color`, and with `pedestal` one at its feet in a
    /// slot of its own, the size given, which a stage splits off.
    fn mannequin(x: f32, color: [f32; 4], pedestal: Option<f32>) -> Mesh {
        let vertex = |position: [f32; 3]| Vertex {
            position,
            normal: [0.0, 0.0, 1.0],
            outline_normal: [0.0, 0.0, 1.0],
            uv: [0.0, 0.0],
            color: VERTEX_COLOR_NEUTRAL,
            flags: VertexFlags::NONE,
        };
        let swizzles = [Swizzle::IDENTITY; AnimeCharacterMaterial::TEXTURE_SLOTS.len()];
        let material = |color| {
            let document = AnimeCharacterMaterial { base_color: color, ..AnimeCharacterMaterial::default() };
            Material::from_document(&document, &swizzles).expect("a valid material")
        };
        let mut vertices = vec![vertex([x, 0.25, 0.0]), vertex([1.0, 0.25, 0.0]), vertex([0.0, 2.0, 0.0])];
        let mut indices = vec![0, 1, 2];
        let mut submeshes = vec![Submesh { first_index: 0, index_count: 3, material: 0 }];
        let mut slots = vec![MaterialSlot::embedded("skin", material(color))];
        if let Some(size) = pedestal {
            vertices.extend([vertex([-size, 0.0, 0.0]), vertex([size, 0.0, 0.0]), vertex([0.0, 0.25, 0.0])]);
            indices.extend([3, 4, 5]);
            submeshes.push(Submesh { first_index: 3, index_count: 3, material: 1 });
            slots.push(MaterialSlot::embedded("Pedestal", material([0.1, 0.8, 0.2, 1.0])));
        }
        Mesh::from_vertices(&vertices, indices, submeshes, slots, PositionFormat::Unorm16)
    }

    const PALE: [f32; 4] = [0.9, 0.9, 0.9, 1.0];

    /// The character's mesh on a new version, drawn until it has landed, with no steps between.
    fn land_mannequin(stage: &mut Stage, mesh: &Mesh) {
        let generation = stage.content.server.generation(&stage.content.character);
        let bytes = mesh.to_cooked().expect("cooked");
        let pack = write_pack(vec![packed(MESH, AssetKind::Mesh, &bytes)]).expect("a pack");
        stage.source.insert(PACK, pack);
        stage.content.remount(PACK).expect("the new pack");
        for _ in 0..10_000 {
            stage.pixels();
            if stage.content.server.generation(&stage.content.character) != generation {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("it never landed");
    }

    /// `mesh` on a stage of `layout`, framed.
    fn on_a_studio_floor(mesh: &Mesh, layout: StudioLayout) -> Stage {
        let mut stage = Stage::mannequin_of(mesh);
        let meshes = stage.content.studio_meshes(&mut stage.renderer).expect("the stage's meshes");
        stage.scene.spawn_studio(layout, meshes);
        stage.frame_on_character();
        stage
    }

    /// `mesh` in the rim rig, framed.
    fn in_a_rim_rig(mesh: &Mesh) -> Stage {
        let mut stage = Stage::mannequin_of(mesh);
        let meshes = stage.content.rim_rig_meshes(&mut stage.renderer).expect("the rig's meshes");
        stage.scene.spawn_rim_rig(rims::RimLayout::Angles, meshes);
        stage
    }

    /// Whether two frames show the same thing: a fresh renderer and a replaced one have drawn different
    /// numbers of frames, so a code value or two is nothing.
    fn same_picture(a: &[u8], b: &[u8]) -> bool {
        difference(a, b).0 == 0
    }

    /// A stage draws a copy of the character, split from its pedestal when it was made, so a new version
    /// of the character has to reach that as well, with no rig to say so: its geometry and its embedded
    /// material, under the same handles, as a stage made from it would draw.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_new_character_reaches_the_figure_on_a_stage() {
        let first = mannequin(-1.0, PALE, Some(1.0));
        let moved = mannequin(0.5, PALE, Some(1.0));
        let recolored = mannequin(0.5, [0.8, 0.1, 0.1, 1.0], Some(1.0));
        let mut stage = on_a_studio_floor(&first, StudioLayout::Floor);
        let before = stage.pixels();

        land_mannequin(&mut stage, &moved);
        let after = stage.pixels();
        assert!(!same_picture(&before, &after), "its new shape shows");
        assert!(same_picture(&after, &on_a_studio_floor(&moved, StudioLayout::Floor).pixels()));

        land_mannequin(&mut stage, &recolored);
        let colored = stage.pixels();
        assert!(!same_picture(&after, &colored), "its new color shows");
        assert!(same_picture(&colored, &on_a_studio_floor(&recolored, StudioLayout::Floor).pixels()));
    }

    /// The rim rig's figures are a copy of their own.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_new_character_reaches_the_figures_of_a_rim_rig() {
        let first = mannequin(-1.0, PALE, Some(1.0));
        let new = mannequin(0.5, [0.8, 0.1, 0.1, 1.0], Some(1.0));
        let mut stage = in_a_rim_rig(&first);
        let before = stage.pixels();

        land_mannequin(&mut stage, &new);
        let after = stage.pixels();
        assert!(!same_picture(&before, &after), "the new version shows");
        assert!(same_picture(&after, &in_a_rim_rig(&new).pixels()));
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn repeated_pedestal_changes_release_obsolete_meshes() {
        let with = mannequin(-1.0, PALE, Some(1.0));
        let without = mannequin(-1.0, PALE, None);
        let mut stage = on_a_studio_floor(&with, StudioLayout::Floor);
        for _ in 0..8 {
            stage.pixels();
        }
        let initial = stage.renderer.stats();
        for _ in 0..4 {
            land_mannequin(&mut stage, &without);
            land_mannequin(&mut stage, &with);
        }
        for _ in 0..16 {
            stage.pixels();
        }
        let final_stats = stage.renderer.stats();
        assert_eq!(final_stats.retiring, 0, "{final_stats:?}");
        assert_eq!(final_stats.meshes, initial.meshes, "{final_stats:?}");
        assert_eq!(final_stats.materials, initial.materials, "{final_stats:?}");
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn failed_watcher_preparation_keeps_the_primary_and_all_derived_meshes() {
        use std::sync::atomic::{AtomicU32, Ordering};
        struct Reject(Arc<AtomicU32>);
        impl UploadWatcher for Reject {
            fn prepare_material<'t>(
                &mut self,
                _: AssetId,
                _: u32,
                _: &ArchivedMaterial,
                _: &dyn Fn(AssetId) -> Option<&'t GpuTexture>,
                _: &mut Renderer,
            ) -> Result<Vec<(MaterialHandle, MaterialHandle)>, UploadError> {
                Ok(Vec::new())
            }
            fn commit_material(&mut self) {}
            fn discard_material(&mut self, _: &mut Renderer) {}
            fn prepare_character(
                &mut self,
                _: u32,
                _: &ArchivedMesh,
                _: &dyn Fn(AssetId) -> Option<MaterialHandle>,
                _: &mut Renderer,
            ) -> Result<Vec<(MeshHandle, MeshHandle)>, UploadError> {
                self.0.fetch_add(1, Ordering::Relaxed);
                Err(io::Error::other("injected watcher refusal").into())
            }
            fn commit_character(&mut self) {
                panic!("a refused upload cannot commit");
            }
            fn discard_character(&mut self, _: &mut Renderer) {
                self.0.fetch_add(1, Ordering::Relaxed);
            }
            fn for_new_renderer(&self) -> Box<dyn UploadWatcher> {
                Box::new(Self(self.0.clone()))
            }
        }
        let first = mannequin(-1.0, PALE, Some(1.0));
        let changed = mannequin(0.5, PALE, None);
        let mut stage = on_a_studio_floor(&first, StudioLayout::Floor);
        let before = stage.pixels();
        let held = stage.content.character_mesh().expect("kept").clone();
        let old_handles = stage.content.gpu.copies.studio;
        let calls = Arc::new(AtomicU32::new(0));
        stage.content.watch_uploads(Box::new(Reject(calls.clone())));
        let bytes = changed.to_cooked().expect("cooked");
        let pack = write_pack(vec![packed(MESH, AssetKind::Mesh, &bytes)]).expect("pack");
        stage.source.insert(PACK, pack);
        stage.content.remount(PACK).expect("remounted");
        let timer = Stopwatch::start();
        while calls.load(Ordering::Relaxed) == 0 {
            stage.pixels();
            std::thread::sleep(std::time::Duration::from_millis(1));
            assert!(timer.elapsed() < std::time::Duration::from_secs(30));
        }
        assert_eq!(calls.load(Ordering::Relaxed), 2, "prepared and discarded");
        assert_eq!(stage.content.character_mesh(), Some(&held));
        assert_eq!(stage.content.gpu.copies.studio, old_handles);
        assert!(same_picture(&before, &stage.pixels()), "the failed edit changed no drawn mesh");
    }

    /// A pedestal can come and go with a new version, and a plinth stands where the pedestal's bounds say.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_new_character_brings_its_pedestal_or_leaves_it_out() {
        let with = mannequin(-1.0, PALE, Some(1.0));
        let without = mannequin(-1.0, PALE, None);
        let mut stage = on_a_studio_floor(&with, StudioLayout::Floor);
        let before = stage.pixels();
        land_mannequin(&mut stage, &without);
        let gone = stage.pixels();
        assert!(!same_picture(&before, &gone), "the pedestal's gone");
        assert!(same_picture(&gone, &on_a_studio_floor(&without, StudioLayout::Floor).pixels()));
        land_mannequin(&mut stage, &with);
        assert!(
            same_picture(&stage.pixels(), &on_a_studio_floor(&with, StudioLayout::Floor).pixels()),
            "and it's back"
        );

        let mut stage = on_a_studio_floor(&with, StudioLayout::Plinth);
        let narrow = mannequin(-1.0, PALE, Some(0.25));
        let before = stage.pixels();
        land_mannequin(&mut stage, &narrow);
        let after = stage.pixels();
        assert!(!same_picture(&before, &after), "the plinth takes the pedestal's size");
        assert!(same_picture(&after, &on_a_studio_floor(&narrow, StudioLayout::Plinth).pixels()));
    }

    /// `ids`, each a clip like [`SWING`] for the character, as a pack holds them.
    fn more_swings(ids: &[AssetId]) -> Vec<PackAsset> {
        let clip = swing(HumanBone::REQUIRED.len());
        let bytes = clip.to_cooked().expect("cooked");
        ids.iter().map(|&id| packed_with(id, AssetKind::Clip, &bytes, vec![SKELETON])).collect()
    }

    /// The IDs of a whole graph's worth of clips that aren't [`SWING`].
    fn a_graphs_worth_of_other_clips() -> Vec<AssetId> {
        (0..sapphire_assets::graph::MAX_GRAPH_CLIPS)
            .map(|index| AssetId::from_bytes([0x80 + index as u8; 16]))
            .collect()
    }

    /// A graph naming `ids`, looping the first in its one state.
    fn graph_naming(ids: &[AssetId]) -> GraphProgram {
        let clips: Vec<String> = ids
            .iter()
            .enumerate()
            .map(|(index, id)| format!(r#"(name: "clip {index}", source: "{id}")"#))
            .collect();
        let text = format!(
            r#"(type: "sapphire::assets::AnimGraph", version: 1, data: (
                clips: [{clips}],
                locomotion: (
                    start: "ground",
                    states: [(name: "ground", plays: Clip(clip: "clip 0", looping: true))],
                ),
                combat: (decay: 5, exit: 5, moves: []),
            ))"#,
            clips = clips.join(", "),
        );
        cooked(&text)
    }

    /// [`SWING`] in two states that take turns as it ends, so a state starts every [`SWING_TICKS`].
    fn turns_graph() -> GraphProgram {
        let text = format!(
            r#"(type: "sapphire::assets::AnimGraph", version: 1, data: (
                clips: [(name: "swing", source: "{SWING}")],
                locomotion: (
                    start: "ground",
                    states: [
                        (name: "ground", plays: Clip(clip: "swing", looping: false)),
                        (name: "again", plays: Clip(clip: "swing", looping: false)),
                    ],
                    transitions: [
                        (from: "ground", to: "again", when: Finished, decay: 1),
                        (from: "again", to: "ground", when: Finished, decay: 1),
                    ],
                ),
                combat: (decay: 5, exit: 5, moves: []),
            ))"#
        );
        cooked(&text)
    }

    /// A frame of a character still swinging: how far its root stands from the rest pose's x 0, and that
    /// no clip it wanted was missing.
    fn swinging(stage: &mut Stage) -> f32 {
        stage.frame();
        let player = stage.scene.graph_player().expect("playing");
        assert_eq!(player.stats().missing_clips, 0, "it read every clip it wanted");
        player.pose().model()[0].translation[0].abs()
    }

    /// A graph can name a whole table's worth of clips, none of them the old graph's, which goes on until
    /// its next state's start and needs its own. Past that it lets them go.
    #[cfg(feature = "dev")]
    #[test]
    #[ignore = "needs a GPU"]
    fn a_whole_new_graph_leaves_the_old_one_its_clips_until_it_comes_in() {
        let others = a_graphs_worth_of_other_clips();
        let mut assets = pack_assets(0.0, 0, turns_graph(), SWING, 0);
        assets.extend(more_swings(&others));
        let mut stage = Stage::over_pack(write_pack(assets).expect("a pack"));
        stage.play_graph();
        stage.frame();

        let Stage { scene, content, renderer, gpu, .. } = &mut stage;
        scene.replace_graph_program(graph_naming(&others), content, renderer, gpu).expect("it binds");
        assert!(stage.scene.graph_player().expect("playing").has_replacement());

        let mut furthest = 0.0f32;
        let mut frames = 0;
        while stage.scene.graph_player().expect("playing").has_replacement() {
            furthest = furthest.max(swinging(&mut stage));
            frames += 1;
            assert!(frames <= 2 * u32::from(SWING_TICKS), "its clip ends, and the next state starts");
        }
        assert!(furthest > 0.5, "it went on swinging: {furthest} m at most");

        let mut furthest = 0.0f32;
        for _ in 0..SWING_TICKS {
            furthest = furthest.max(swinging(&mut stage));
        }
        assert!(furthest > 0.5, "and the new one plays its own: {furthest} m at most");
        let playing: Vec<AssetId> = stage.scene.graph_player().expect("playing").clips_in_use().collect();
        assert_eq!(playing, others, "the new graph's, and nothing waits");
    }

    /// The same from a pack, which names the new clips before anything has bound them.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_whole_new_graph_from_a_pack_leaves_the_old_one_its_clip() {
        let others = a_graphs_worth_of_other_clips();
        let mut stage = Stage::new();
        stage.play_graph();
        stage.frame();

        let graph = graph_naming(&others);
        let mut assets = pack_assets(0.0, 0, graph.clone(), others[0], 0);
        assets.retain(|asset| asset.id != GRAPH);
        // As a cook's does, it names them all as what it depends on.
        let cooked = graph.to_cooked().expect("cooked");
        assets.push(packed_with(GRAPH, AssetKind::AnimGraph, &cooked, others.clone()));
        assets.extend(more_swings(&others));
        stage.source.insert(PACK, write_pack(assets).expect("a pack"));
        stage.content.remount(PACK).expect("the new pack");
        stage.frames_until(|stage| stage.scene.graph_player().expect("playing").has_replacement());

        let mut furthest = 0.0f32;
        for _ in 0..SWING_TICKS {
            furthest = furthest.max(swinging(&mut stage));
        }
        assert!(stage.scene.graph_player().expect("playing").has_replacement(), "and it's still waiting");
        assert!(furthest > 0.5, "the character went on swinging: {furthest} m at most");
    }

    /// An edit that takes every clip it names and then doesn't bind changes nothing: the graph playing and
    /// the one waiting both still have theirs, and a later edit drops what nothing reads.
    #[cfg(feature = "dev")]
    #[test]
    #[ignore = "needs a GPU"]
    fn a_new_graph_that_wont_bind_leaves_every_graph_its_clips() {
        let others = a_graphs_worth_of_other_clips();
        let mut assets = pack_assets(0.0, 0, swing_graph(5), SWING, 0);
        assets.extend(more_swings(&others));
        let mut stage = Stage::over_pack(write_pack(assets).expect("a pack"));
        stage.play_graph();
        stage.frame();
        let Stage { scene, content, renderer, gpu, .. } = &mut stage;

        let waiting = graph_naming(&[OTHER_SWING]);
        scene.replace_graph_program(waiting, content, renderer, gpu).expect("it binds");

        // The last it names is another skeleton's, which only binding finds.
        let mut named = others.clone();
        *named.last_mut().expect("some") = OTHER_RIGS_SWING;
        let error = scene
            .replace_graph_program(graph_naming(&named), content, renderer, gpu)
            .expect_err("another skeleton's clip");
        assert!(error.contains("clip 63"), "{error}");

        let table = content.character_clips();
        assert!(table.clip(SWING).is_some(), "the graph playing's");
        assert!(table.clip(OTHER_SWING).is_some(), "the graph waiting's");
        let mut furthest = 0.0f32;
        for _ in 0..SWING_TICKS {
            furthest = furthest.max(swinging(&mut stage));
        }
        assert!(furthest > 0.5, "the character went on swinging: {furthest} m at most");
        assert!(stage.scene.graph_player().expect("playing").has_replacement(), "and the other's waiting");

        // A good edit takes the waiting graph's place, and nothing reads what the bad one named.
        let Stage { scene, content, renderer, gpu, .. } = &mut stage;
        scene.replace_graph_program(graph_naming(&others[..1]), content, renderer, gpu).expect("it binds");
        let table = content.character_clips();
        assert!(table.clip(SWING).is_some(), "the graph playing's");
        assert!(table.clip(others[0]).is_some(), "the new one's");
        assert!(table.clip(others[1]).is_none(), "nothing reads what the bad edit named");

        // Nor, by the next edit, the graph that one took the place of. However many come before a state
        // starts, what's held is what three graphs name.
        scene.replace_graph_program(graph_naming(&others[1..2]), content, renderer, gpu).expect("it binds");
        let table = content.character_clips();
        assert!(table.clip(SWING).is_some(), "the graph playing's");
        assert!(table.clip(others[1]).is_some(), "the new one's");
        assert!(table.clip(OTHER_SWING).is_none(), "no one's");
    }

    /// A cook that lands under a save naming a clip nothing has loaded yet: the graph binds when it lands,
    /// which a first load's generation says nothing of.
    #[cfg(feature = "dev")]
    #[test]
    #[ignore = "needs a GPU"]
    fn a_saved_graph_binds_once_a_clip_it_names_has_landed() {
        let mut stage = Stage::new();
        stage.play_graph();
        stage.frame();
        let folder =
            std::env::temp_dir().join(format!("sapphire_sandbox_landing_graph_{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder");
        let file = folder.join("character.animgraph.ron");
        stage.content.read_graphs_from(vec![(GraphKey::playable(KIND), file.clone())]);

        let text = swing_document(4).replace(&SWING.to_string(), &OTHER_SWING.to_string());
        std::fs::write(&file, text).expect("the save");
        stage.source.insert(PACK, pack_with_decay(0.0, 0, 7));
        stage.content.remount(PACK).expect("the new pack");
        stage.frames_until(|stage| stage.scene.graph_player().expect("playing").has_replacement());
        assert_eq!(decay_of(stage.content.character_graph().expect("a graph")), 4);
        let wanted: Vec<AssetId> = stage.scene.graph_player().expect("playing").clips_in_use().collect();
        assert_eq!(wanted, [SWING, OTHER_SWING], "the graph playing's, and the save's");
        std::fs::remove_dir_all(&folder).expect("cleaned up");
    }

    /// An edited graph over live link (M2 T2): it binds at once and waits for the next state's start like
    /// a new version from a pack, it stays what binds until one comes, and one that can't bind leaves
    /// everything as it was.
    #[cfg(feature = "dev")]
    #[test]
    #[ignore = "needs a GPU"]
    fn an_edited_graph_waits_for_the_next_states_start_until_a_pack_replaces_it() {
        let mut stage = Stage::new();
        stage.play_graph();
        stage.frame();
        let Stage { scene, content, renderer, gpu, .. } = &mut stage;

        let mut missing = swing_graph(4);
        missing.clips.iter_mut().for_each(|clip| clip.id = AssetId::from_bytes([9; 16]));
        let error = scene.replace_graph_program(missing, content, renderer, gpu).expect_err("no such clip");
        assert!(error.contains("swing"), "{error}");
        assert!(!scene.graph_player().expect("playing").has_replacement());

        scene.replace_graph_program(swing_graph(4), content, renderer, gpu).expect("it binds");
        assert!(scene.graph_player().expect("playing").has_replacement());
        assert_eq!(decay_of(content.character_graph().expect("a graph")), 4);
        assert!(scene.graph_player().expect("playing").has_replacement());
        assert!(!content.take_graph_changed(), "its own clips are nothing new");

        stage.source.insert(PACK, pack_with_decay(0.0, 0, 9));
        stage.content.remount(PACK).expect("the new pack");
        for _ in 0..1000 {
            stage.frame();
            if decay_of(stage.content.character_graph().expect("a graph")) == 9 {
                return;
            }
        }
        panic!("the cook of the document should win over the edit it came after");
    }

    /// A cook reads a document when it starts, so one that started before the newest save brings what the
    /// file said then, which mustn't undo the save with nothing to say so. Arriving later doesn't make it
    /// newer: the file is the word, and a cook of what it says, or a file that says nothing, leaves the
    /// cook's.
    #[cfg(feature = "dev")]
    #[test]
    #[ignore = "needs a GPU"]
    fn a_cook_older_than_the_newest_save_leaves_the_saved_graph_playing() {
        let mut stage = Stage::new();
        stage.play_graph();
        stage.frame();
        let folder =
            std::env::temp_dir().join(format!("sapphire_sandbox_older_graph_{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder");
        let file = folder.join("character.animgraph.ron");
        stage.content.read_graphs_from(vec![(GraphKey::playable(KIND), file.clone())]);
        let bound = |stage: &Stage| decay_of(stage.content.character_graph().expect("a graph"));
        let land = |stage: &mut Stage, decay: u32| {
            let versions = stage.content.graph_versions();
            stage.source.insert(PACK, pack_with_decay(0.0, 0, decay));
            stage.content.remount(PACK).expect("the new pack");
            stage.frames_until(|stage| {
                stage.content.graph_versions() != versions && stage.content.character_graph().is_ok()
            });
        };

        // Saved as a cook of an earlier save ran: 4, where it read 7.
        std::fs::write(&file, swing_document(4)).expect("the save");
        let Stage { scene, content, renderer, gpu, .. } = &mut stage;
        scene.replace_graph_program(swing_graph(4), content, renderer, gpu).expect("it binds");
        land(&mut stage, 7);
        assert_eq!(bound(&stage), 4, "the save stands");
        assert!(stage.scene.graph_player().expect("playing").has_replacement(), "and it's what comes next");
        stage.frame();
        assert_eq!(bound(&stage), 4, "from then on");

        // The next cook reads the save, and is no edit.
        land(&mut stage, 4);
        assert_eq!(bound(&stage), 4);

        // A newer save, with no edit taken of it, and a cook of it: what they say is the graph.
        std::fs::write(&file, swing_document(9)).expect("the save");
        land(&mut stage, 9);
        assert_eq!(bound(&stage), 9);

        // A file that doesn't read says nothing against a cook, and nor does none.
        std::fs::write(&file, "half a docu").expect("half a save");
        land(&mut stage, 11);
        assert_eq!(bound(&stage), 11);
        std::fs::remove_dir_all(&folder).expect("cleaned up");
        land(&mut stage, 12);
        assert_eq!(bound(&stage), 12);
    }

    /// A save can read and still not bind, naming a clip nothing has cooked. Live tuning refuses it, and a
    /// cook that lands mustn't take it up in the cook's place: moves fall back on what a cook made, and so
    /// does this, or the graph playing goes on being older than both, with nothing that can bind.
    #[cfg(feature = "dev")]
    #[test]
    #[ignore = "needs a GPU"]
    fn a_saved_graph_that_cant_bind_doesnt_keep_a_cook_out() {
        let mut stage = Stage::new();
        stage.play_graph();
        stage.frame();
        let folder =
            std::env::temp_dir().join(format!("sapphire_sandbox_unbound_graph_{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder");
        let file = folder.join("character.animgraph.ron");
        stage.content.read_graphs_from(vec![(GraphKey::playable(KIND), file.clone())]);

        let nothing_cooked = AssetId::from_bytes([0x33; 16]);
        let text = swing_document(4).replace(&SWING.to_string(), &nothing_cooked.to_string());
        std::fs::write(&file, text).expect("the save");
        let versions = stage.content.graph_versions();
        stage.source.insert(PACK, pack_with_decay(0.0, 0, 7));
        stage.content.remount(PACK).expect("the new pack");
        stage.frames_until(|stage| {
            stage.content.graph_versions() != versions && stage.content.character_graph().is_ok()
        });
        std::fs::remove_dir_all(&folder).expect("cleaned up");
        assert_eq!(decay_of(stage.content.character_graph().expect("a graph")), 7, "the cook's");
        assert!(stage.scene.graph_player().expect("playing").has_replacement(), "and it's what comes next");
    }

    /// [`swing_document`] with a blink no character here can bind, though it reads and its clip is in the
    /// pack: the test rig has no expressions, and the enemy binds with no rig at all.
    #[cfg(feature = "dev")]
    fn blinking_document(decay: u32) -> String {
        swing_document(decay).replace(
            "combat:",
            r#"blink: Some((expression: "wink", every: (150, 360), close: 3, hold: 1, open: 7)), combat:"#,
        )
    }

    /// [`blinking_document`], as a cook makes it: a cook reads the same file a save writes.
    #[cfg(feature = "dev")]
    fn blinking_graph(decay: u32) -> GraphProgram {
        cooked(&blinking_document(decay))
    }

    /// A save can read, name clips the pack holds, and still not fit the character, in a way no landing
    /// changes. Live tuning refuses it, and a cook that lands reads the file again: it mustn't stay in the
    /// cook's place with nothing that can bind.
    #[cfg(feature = "dev")]
    #[test]
    #[ignore = "needs a GPU"]
    fn a_saved_graph_that_never_fits_gives_way_to_the_cook() {
        let other_rigs = swing_document(4).replace(&SWING.to_string(), &OTHER_RIGS_SWING.to_string());
        for (why, save) in
            [("an expression the rig lacks", blinking_document(4)), ("another rig's clip", other_rigs)]
        {
            let mut stage = Stage::new();
            stage.play_graph();
            stage.frame();
            let folder =
                std::env::temp_dir().join(format!("sapphire_sandbox_unfit_graph_{}", std::process::id()));
            std::fs::create_dir_all(&folder).expect("a folder");
            let file = folder.join("character.animgraph.ron");
            stage.content.read_graphs_from(vec![(GraphKey::playable(KIND), file.clone())]);
            std::fs::write(&file, save).expect("the save");

            stage.source.insert(PACK, pack_with_decay(0.0, 0, 7));
            stage.content.remount(PACK).expect("the new pack");
            stage.frames_until(|stage| stage.scene.graph_player().expect("playing").has_replacement());
            std::fs::remove_dir_all(&folder).expect("cleaned up");
            assert_eq!(decay_of(stage.content.character_graph().expect("a graph")), 7, "{why}");
        }
    }

    /// A new character waits for a graph that binds. A save that never will mustn't keep it waiting when
    /// the cook's does, nor have the next save refused as if something were still landing.
    #[cfg(feature = "dev")]
    #[test]
    #[ignore = "needs a GPU"]
    fn a_saved_graph_that_never_fits_doesnt_keep_a_new_character_waiting() {
        let mut stage = Stage::new();
        stage.play_graph();
        stage.frame();
        let joints = stage.joints();
        let folder =
            std::env::temp_dir().join(format!("sapphire_sandbox_unfit_waiting_{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder");
        let file = folder.join("character.animgraph.ron");
        stage.content.read_graphs_from(vec![(GraphKey::playable(KIND), file.clone())]);
        std::fs::write(&file, blinking_document(4)).expect("the save");

        stage.source.insert(PACK, pack_with_decay(0.0, 1, 7));
        stage.content.remount(PACK).expect("the new pack");
        stage.frames_until(|stage| stage.joints() != joints);
        std::fs::remove_dir_all(&folder).expect("cleaned up");
        assert_eq!(stage.joints(), joints + 1);
        assert_eq!(decay_of(stage.content.character_graph().expect("a graph")), 7, "the cook's");

        let Stage { scene, content, renderer, gpu, .. } = &mut stage;
        scene.replace_graph_program(swing_graph(4), content, renderer, gpu).expect("nothing's landing");
        assert!(scene.graph_player().expect("playing").has_replacement());
    }

    /// A cook reads what was saved, so a graph that never fits can be the cook's too, and then a new
    /// character has nothing to wait for but the correction. That has to reach it.
    #[cfg(feature = "dev")]
    #[test]
    #[ignore = "needs a GPU"]
    fn a_corrected_save_ends_a_new_characters_wait_for_a_graph_that_fits() {
        let mut stage = Stage::new();
        stage.play_graph();
        stage.frame();
        let joints = stage.joints();
        stage.source.insert(PACK, pack_of_graph(0.0, 1, blinking_graph(7), SWING, 0));
        stage.content.remount(PACK).expect("the new pack");
        stage.frames_until(|stage| {
            stage.versions() == (1, 1, 1) && stage.content.character_graph().is_ok_and(|g| g.blink.is_some())
        });
        for _ in 0..30 {
            stage.frame();
        }
        assert_eq!(stage.joints(), joints, "it keeps what it has");

        let Stage { scene, content, renderer, gpu, .. } = &mut stage;
        let error = scene
            .replace_graph_program(blinking_graph(4), content, renderer, gpu)
            .expect_err("that one doesn't fit either");
        assert!(error.contains("wink"), "it says why: {error}");
        assert_eq!(stage.joints(), joints, "it still keeps what it has");

        let Stage { scene, content, renderer, gpu, .. } = &mut stage;
        scene.replace_graph_program(swing_graph(4), content, renderer, gpu).expect("that one does");
        assert_eq!(stage.joints(), joints + 1, "it started over on the new joints");
        assert_eq!(decay_of(stage.content.character_graph().expect("a graph")), 4);
        stage.frame();
        assert_eq!(stage.joints(), joints + 1);
    }

    /// A new character's parts land apart, so a save its clips don't fit yet is only early, and it stays
    /// the word: a save can be newer than what the cook read.
    #[cfg(feature = "dev")]
    #[test]
    #[ignore = "needs a GPU"]
    fn a_saved_graph_outlasts_a_new_character_landing_in_parts() {
        let mut stage = Stage::new();
        stage.play_graph();
        stage.frame();
        let joints = stage.joints();
        let folder =
            std::env::temp_dir().join(format!("sapphire_sandbox_early_graph_{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder");
        let file = folder.join("character.animgraph.ron");
        stage.content.read_graphs_from(vec![(GraphKey::playable(KIND), file.clone())]);
        std::fs::write(&file, swing_document(4)).expect("the save");

        stage.recook_all_but(&[SWING, OTHER_SWING], 1, 7);
        stage.until((1, 1, 1));
        stage.frames_until(|stage| stage.content.character_graph().is_ok_and(|g| decay_of(g) == 4));
        for _ in 0..30 {
            stage.frame();
        }
        assert_eq!(stage.joints(), joints, "its clips aren't here yet");
        assert_eq!(decay_of(stage.content.character_graph().expect("a graph")), 4, "still the save");

        stage.source.insert(PACK, pack_with_decay(0.0, 1, 7));
        stage.content.remount(PACK).expect("the rest of it");
        stage.frames_until(|stage| stage.joints() != joints);
        std::fs::remove_dir_all(&folder).expect("cleaned up");
        assert_eq!(decay_of(stage.content.character_graph().expect("a graph")), 4, "and it binds");
    }

    /// A fight's player plays a graph, so an edit of it takes as the graph show's does.
    #[cfg(feature = "dev")]
    #[test]
    #[ignore = "needs a GPU"]
    fn a_fighters_graph_takes_an_edit() {
        let mut stage = Stage::new();
        stage.content.load_graph(KIND, &mut stage.renderer, &stage.gpu).expect("the graph");
        let driver = lookdev::graph_driver(&stage.content, KIND).expect("a driver");
        stage.scene.pose_character_by_graph(driver);
        let Stage { scene, content, renderer, gpu, .. } = &mut stage;
        scene.replace_graph_program(swing_graph(4), content, renderer, gpu).expect("a fighter plays a graph");
        assert_eq!(decay_of(content.character_graph().expect("a graph")), 4);
        stage.frame();
        assert!(stage.scene.graph_player().expect("playing").has_replacement());
    }

    /// A new version of the character under a graph: the graph plays on, on the new joints, posed on the
    /// first frame that draws them.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_new_skeleton_under_a_graph_plays_on() {
        let mut stage = Stage::new();
        stage.play_graph();
        let joints = HumanBone::REQUIRED.len() as u32;
        let per_joint = stage.frame().palette_bytes / joints;
        assert!(per_joint > 0);
        stage.frame();

        // The clip gets the new joint too, and the graph can't bind without it: it may land after the rest.
        stage.recook(0.0, 1);
        let settled = stage.until((1, 1, 1));
        assert_eq!(settled.ignored_poses, 0, "{settled:?}");
        stage.frames_until(|stage| stage.joints() == joints as usize + 1);
        let mut palette = settled.palette_bytes;
        for _ in 0..4 {
            let stats = stage.frame();
            assert_eq!(stats.ignored_poses, 0, "{stats:?}");
            palette = stats.palette_bytes;
        }
        assert_eq!(palette, (joints + 1) * per_joint, "posed on its new palette, every frame");
    }

    /// A new version of the character whose clips land after the rest of it, as a cook's pack can: the
    /// graph can't bind to the new skeleton until they do, so it keeps its pose, and the clips' landing
    /// starts its driver on the new joints rather than handing a binding to the old ones.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_graph_waits_for_clips_that_land_after_the_new_character() {
        let mut stage = Stage::new();
        stage.play_graph();
        let joints = HumanBone::REQUIRED.len();
        let per_joint = stage.frame().palette_bytes as usize / joints;
        assert!(per_joint > 0);
        stage.frame();

        stage.recook_all_but(&[SWING, OTHER_SWING], 1, 5);
        stage.until((1, 1, 1));
        for _ in 0..20 {
            stage.frame();
        }
        assert_eq!(stage.joints(), joints, "it keeps what it has");
        let waiting = stage.scene.graph_player().expect("playing");
        assert!(!waiting.has_replacement(), "nothing bound to the new joints yet");

        stage.recook(0.0, 1);
        stage.frames_until(|stage| stage.joints() != joints);
        assert_eq!(stage.joints(), joints + 1, "the clips landed, and it's on the new joints");
        for _ in 0..4 {
            let stats = stage.frame();
            assert_eq!(stats.ignored_poses, 0, "{stats:?}");
            assert_eq!(stats.palette_bytes as usize, (joints + 1) * per_joint, "and it plays");
        }
    }

    /// A rig and a skeleton with a joint more, then clips for them, with the mesh still to come: the clips
    /// bind to the new skeleton, but the character keeps the pose of the mesh it has, and neither their
    /// landing nor an edit hands that pose a binding to other joints.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_character_waits_for_the_rest_of_a_new_version_to_land() {
        let mut stage = Stage::new();
        stage.play_graph();
        stage.frame();
        let joints = stage.joints();

        stage.recook_all_but(&[MESH, SWING, OTHER_SWING], 1, 5);
        stage.until((0, 1, 1));
        let versions = stage.content.graph_versions();
        stage.recook_all_but(&[MESH], 1, 5);
        stage.frames_until(|stage| stage.content.graph_versions() != versions);
        assert_eq!(stage.joints(), joints, "it keeps what it has");
        let waiting = stage.scene.graph_player().expect("playing");
        assert!(!waiting.has_replacement(), "a graph bound to other joints waits with it");

        let Stage { scene, content, renderer, gpu, .. } = &mut stage;
        let error = scene
            .replace_graph_program(swing_graph(4), content, renderer, gpu)
            .expect_err("an edit waits with it");
        assert!(error.contains("still landing"), "{error}");
        assert!(!scene.graph_player().expect("playing").has_replacement());

        stage.recook(0.0, 1);
        stage.frames_until(|stage| stage.joints() != joints);
        assert_eq!(stage.joints(), joints + 1, "the rest landed, and so did it");

        // It's over: an edit takes as it did before.
        let Stage { scene, content, renderer, gpu, .. } = &mut stage;
        scene.replace_graph_program(swing_graph(4), content, renderer, gpu).expect("nothing's landing");
        assert!(scene.graph_player().expect("playing").has_replacement());
    }

    /// The look-dev character's ragdoll is made for its skeleton's joints, so one of a version with a joint more
    /// stands up without it, and its defeat plays as its graph has it.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_new_version_of_a_graph_character_lets_its_ragdoll_go() {
        use sapphire_assets::ragdoll::{BodyShape, RagdollBody};
        let mut stage = Stage::new();
        stage.play_graph();
        let driver = lookdev::graph_driver(&stage.content, KIND).expect("a driver");
        let hips = RagdollBody {
            joint: 0,
            shape: BodyShape::Box { half_extents: Vec3::splat(0.1) },
            offset: Vec3::ZERO,
            turn: Quat::IDENTITY,
        };
        let profile = sapphire_ragdoll::RagdollProfile { bodies: vec![hips], joints: Vec::new() };
        // The test character's bones all hang from one, which no body does, so it's made on others, as many.
        let count = driver.pose_to_fit().joint_count();
        let bone = |joint: u16| Joint {
            name: String::new(),
            parent: joint.checked_sub(1),
            rest: JointTransform::IDENTITY,
        };
        let (skeleton, body) = crate::limbed::limbed((0..count as u16 - 12).map(bone).collect());
        let bytes = skeleton.to_cooked().expect("cooked");
        let skeleton = Skeleton::read(&bytes).expect("a skeleton");
        let pose = sapphire_anim::CharacterPose::new(skeleton, &[], &[], Vec::new());
        assert_eq!(pose.joint_count(), count);
        let fall = RagdollDriver::new(&profile, body.into(), &pose).expect("valid");
        stage.scene.play_graph(driver, GraphShow::new(GraphScript::Defeat));
        stage.scene.fall_on_defeat(fall);
        stage.frame();
        let joints = stage.joints();

        // It lands before the script's defeat, which waits for a step.
        stage.recook(0.0, 1);
        for _ in 0..10_000 {
            stage.content.update(&mut stage.renderer, &stage.gpu);
            stage.scene.follow_content(&mut stage.content, &mut ());
            if stage.joints() != joints {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(stage.joints(), joints + 1, "the new version landed");
        for _ in 0..40 {
            stage.frame();
            assert_eq!(stage.scene.anim_stats().ragdolls, 0);
        }
        assert_eq!(stage.scene.ragdoll_slots_mut().held(), 0);
    }

    /// The pixels of `a` and `b` that differ by more than a little, and their center along x.
    fn difference(a: &[u8], b: &[u8]) -> (usize, f32) {
        let (mut count, mut sum) = (0, 0.0);
        for (index, (a, b)) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0).enumerate() {
            if a.iter().zip(b).take(3).any(|(a, b)| a.abs_diff(*b) > 8) {
                count += 1;
                sum += (index % SIDE as usize) as f32;
            }
        }
        (count, if count > 0 { sum / count as f32 } else { 0.0 })
    }

    /// Review RC-1 says why a first frame matters: a renderer starts a new instance in its bind pose,
    /// so a pose that reaches it a frame late shows as a pop to the T-pose. A moved joint moves
    /// pixels, and the first frame of a clip already draws the clip.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_moved_joint_moves_pixels_from_the_first_frame() {
        // The bind pose, held (the triangle hangs from the root, which holding doesn't turn).
        let mut held = Stage::new();
        held.frame_on_character();
        let bind = held.pixels();
        assert_eq!(bind, held.pixels(), "a held pose draws the same");

        // A clip's first frame, with no step before it: 0.75 m to the character's right already.
        let mut stage = Stage::new();
        stage.play_swing();
        let first = stage.pixels();
        let (moved, _) = difference(&bind, &first);
        assert!(moved > 16, "the first frame isn't the bind pose: {moved} pixels differ");

        // Half the swing later, back where the bind pose has it: the clip's position, not the
        // first frame's, and through the skinning that drew it.
        for _ in 0..SWING_TICKS / 2 {
            stage.scene.step();
        }
        let centered = stage.pixels();
        let (off, _) = difference(&bind, &centered);
        assert!(off < moved / 4, "at its bind position by now: {off} pixels off, {moved} before");

        // The swing's far side moved the other way across the target from the first frame.
        for _ in 0..SWING_TICKS / 2 - 1 {
            stage.scene.step();
        }
        let far = stage.pixels();
        let (_, toward_first) = difference(&centered, &first);
        let (_, toward_far) = difference(&centered, &far);
        assert!(difference(&first, &far).0 > 16, "moved");
        assert!(
            (toward_first - toward_far).abs() > 1.0,
            "the two sides differ across the target: {toward_first} and {toward_far}"
        );

        // A step with a stopped clock draws the same and skins nothing.
        stage.scene.world_clock_mut().0.push_scale(sapphire_time::ScaleSource::Debug, 0).expect("room");
        stage.frame();
        let frozen = stage.frame();
        assert_eq!((frozen.skinned, frozen.palette_bytes), (0, 0), "{frozen:?}");
    }

    /// A clip plays on across a new skeleton, with no frame drawing a palette that doesn't fit.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_clip_plays_on_across_a_new_skeleton() {
        let mut stage = Stage::new();
        stage.play_swing();
        let joints = HumanBone::REQUIRED.len() as u32;
        let per_joint = stage.frame().palette_bytes / joints;
        assert!(per_joint > 0);
        assert_eq!(stage.frame().palette_bytes, joints * per_joint, "moving, so sent each frame");

        stage.recook(0.0, 1);
        let settled = stage.until((1, 1, 1));
        assert_eq!(settled.ignored_poses, 0, "{settled:?}");
        // Its clip came with it, so the character goes on moving with its new palette.
        for _ in 0..5 {
            let frame = stage.frame();
            assert_eq!(frame.ignored_poses, 0, "{frame:?}");
            assert_eq!(frame.palette_bytes, (joints + 1) * per_joint, "the new palette: {frame:?}");
        }
    }

    /// The stage makes a playable's ragdoll one way, and it's held to the playable's own body.
    #[test]
    fn a_playables_ragdoll_is_held_to_its_body() {
        use sapphire_assets::ragdoll::{BodyShape, RagdollBody, RagdollJoint};
        use sapphire_body::{Physique, SegmentId};

        let (skeleton_id, mesh) = (AssetId::from_bytes([0x74; 16]), AssetId::from_bytes([0x75; 16]));
        let (body, parents) = crate::limbed::plain::body(skeleton_id);
        let rest = JointTransform { translation: [0.0, 0.1, 0.0], ..JointTransform::IDENTITY };
        let joints: Vec<_> =
            parents.iter().map(|&parent| Joint { name: String::new(), parent, rest }).collect();
        let skeleton = Skeleton::new(&joints).to_cooked().expect("cooked");
        let pose = sapphire_anim::CharacterPose::new(
            Skeleton::read(&skeleton).expect("a skeleton"),
            &[],
            &[],
            Vec::new(),
        );
        // Its pelvis and its abdomen, which bends as far as its body says.
        let part = |joint| RagdollBody {
            joint,
            shape: BodyShape::Box { half_extents: Vec3::splat(0.05) },
            offset: Vec3::ZERO,
            turn: Quat::IDENTITY,
        };
        let profile = sapphire_ragdoll::RagdollProfile {
            bodies: vec![part(1), part(2)],
            joints: vec![RagdollJoint {
                parent: 0,
                child: 1,
                anchor_in_parent: Vec3::Y * 0.1,
                anchor_in_child: Vec3::ZERO,
            }],
        };
        let mut assets = pack_assets(0.0, 0, swing_graph(5), SWING, 0);
        let (ragdoll, physique) = (CookedRagdoll::id(skeleton_id), Physique::id(mesh));
        assets.extend([
            packed(skeleton_id, AssetKind::Skeleton, &skeleton),
            packed(ragdoll, AssetKind::Ragdoll, &profile.to_cooked().to_cooked().expect("cooked")),
            packed(physique, AssetKind::Physique, &body.to_cooked().expect("cooked")),
        ]);
        let source = Arc::new(MemoryPackSource::new());
        source.insert(PACK, write_pack(assets).expect("a pack"));
        let live_packs = Arc::new(LivePacks::new(source));
        let mut server = AssetServer::new(live_packs.clone(), AssetBudgets::UNLIMITED);
        server.mount_now(PACK).expect("mounted");
        /// `id`, resident.
        fn held<T: Asset>(server: &mut AssetServer, id: AssetId) -> Handle<T> {
            let handle = server.load_with(id, LoadPriority::Critical).expect("in the pack");
            server.finish(&handle, |_| Ok(())).expect("resident");
            handle
        }
        let character = server.load_with(MESH, LoadPriority::Critical).expect("character");
        let playable = HeldPlayable {
            look: look(),
            mesh: None,
            rig: held(&mut server, RIG),
            skeleton: Some(held(&mut server, skeleton_id)),
            ragdoll: Some(held(&mut server, ragdoll)),
            body: MeshBody::of(held(&mut server, physique)),
            versions: (0, 0, 0),
            fit: None,
            motion: None,
            worn: None,
        };
        let mut content = Content::over_server(server, MESH, character, SKY, live_packs);
        content.playables.push(playable);
        let driver = content.ragdoll_of(KIND, &pose).expect("its own body").expect("a ragdoll");
        let held = driver.ragdoll().body();
        assert_eq!(held.segment(SegmentId::Abdomen), &body.segments[SegmentId::Abdomen.index()]);
    }

    mod owner_exposure {
        use super::*;
        use crate::bodies::{Finished, List, RenderPose};
        use crate::show::SceneShow;
        use sapphire_anim::GraphInput;
        use sapphire_ecs::prelude::Entity;

        struct Cpu {
            content: Content,
            source: Arc<MemoryPackSource>,
        }

        fn source_pack(offset: f32) -> Vec<u8> {
            let mut assets = pack_assets(0.0, 0, swing_graph(5), SWING, 0);
            assets.retain(|asset| asset.id != SWING && asset.id != OTHER_SWING);
            let mut clip = swing(HumanBone::REQUIRED.len());
            clip.translations[0].joint = 1; // A non-root joint; graph root-motion extraction cannot hide it.
            let from = [offset, 1.0, 0.0];
            let to = [offset + 1.0, 1.0, 0.0];
            let range = sapphire_anim::VectorRange::enclosing([from, to]);
            clip.translations[0].range = range;
            clip.vector_keys = vec![range.encode(from), range.encode(to)];
            for id in [SWING, OTHER_SWING] {
                assets.push(packed_with(
                    id,
                    AssetKind::Clip,
                    &clip.to_cooked().expect("clip"),
                    vec![SKELETON],
                ));
            }
            write_pack(assets).expect("pack")
        }

        impl Cpu {
            fn new(pending_last: bool) -> Self {
                let source = Arc::new(MemoryPackSource::new());
                source.insert(PACK, source_pack(0.0));
                let live_packs = Arc::new(LivePacks::new(source.clone()));
                let budgets = AssetBudgets::UNLIMITED;
                let mut server = AssetServer::new(live_packs.clone(), budgets);
                server.mount_now(PACK).expect("mounted");
                let character = server.load_with(MESH, LoadPriority::Critical).expect("character");
                let mut mesh = None;
                server
                    .finish(&character, |upload| {
                        if let Some(value) = upload.get::<Mesh>() {
                            mesh = Some(value.to_mesh()?);
                        }
                        Ok(())
                    })
                    .expect("CPU character decode");
                let mut content = Content::over_server(server, MESH, character, SKY, live_packs);
                content.gpu.character_mesh = mesh;
                let rig = content.server.load_with(RIG, LoadPriority::Critical).expect("rig");
                content.server.finish(&rig, |_| Ok(())).expect("rig ready");
                let skeleton = content.server.load_with(SKELETON, LoadPriority::Critical).expect("skeleton");
                content.server.finish(&skeleton, |_| Ok(())).expect("skeleton ready");
                let held = HeldPlayable {
                    look: look(),
                    mesh: None,
                    rig,
                    skeleton: Some(skeleton),
                    ragdoll: None,
                    body: MeshBody::default(),
                    versions: (0, 0, 0),
                    fit: None,
                    motion: None,
                    worn: None,
                };
                content.playables.push(held);
                content.character_kind = Some(KIND);
                let graph = content.server.load_with(GRAPH, LoadPriority::Critical).expect("graph");
                content.server.finish(&graph, |_| Ok(())).expect("graph ready");
                let mut held = Vec::new();
                for (index, id) in [SWING, OTHER_SWING].into_iter().enumerate() {
                    let handle = content.server.load_with(id, LoadPriority::Critical).expect("clip");
                    if !pending_last || index != 1 {
                        content.server.finish(&handle, |_| Ok(())).expect("clip ready");
                    }
                    held.push((id, handle));
                }
                content.graphs.push((
                    GraphKey::playable(KIND),
                    HeldGraph {
                        graph,
                        clips: held,
                        skeleton: None,
                        source_revision: RefCell::new(SourceRevision::new()),
                        acknowledged: 0,
                        live: None,
                        cooked: 0,
                        pending: None,
                    },
                ));
                content.graphs[0].1.acknowledged = content.graph_versions();
                Self { content, source }
            }

            fn finish_clips(&mut self) {
                let clips = self.content.graphs[0].1.clips.clone();
                for (_, clip) in clips {
                    self.content.server.finish(&clip, |_| Ok(())).expect("clip ready");
                }
            }

            fn remount(&mut self, offset: f32) {
                let targets: Vec<_> = self.content.graphs[0]
                    .1
                    .clips
                    .iter()
                    .map(|(_, clip)| (clip.clone(), self.content.server.generation(clip) + 1))
                    .collect();
                self.source.insert(PACK, source_pack(offset));
                self.content.remount(PACK).expect("remounted");
                // finish sees an old resident payload as Ready while a replacement decodes.
                // Wait on the exact expected generations instead of that old readiness state.
                for _ in 0..10_000 {
                    self.content.server.update();
                    self.content.server.upload(|_| Ok(()));
                    if targets
                        .iter()
                        .all(|(clip, generation)| self.content.server.generation(clip) == *generation)
                    {
                        return;
                    }
                    self.content.server.wait(std::time::Duration::from_millis(1));
                }
                panic!("clip replacements never became resident");
            }
        }

        /// A show that only looks at the stage's own character, posed as `before` until everyone's listed.
        struct Watching {
            character: Entity,
            before: RenderPose,
            listed: bool,
        }

        impl Watching {
            fn has_moved(&self, scene: &Scene) -> bool {
                scene.world().get::<RenderPose>(self.character) != Some(&self.before)
            }
        }

        impl SceneShow for Watching {
            fn place_props(
                &mut self,
                _: f32,
                _: Option<AssetId>,
                _: &mut sapphire_ground::Placing<'_>,
            ) -> bool {
                false
            }

            fn list(&mut self, scene: &mut Scene, list: &mut List, _: &Content, _: f32) {
                assert!(list.of(self.character).is_some(), "the stage lists its own first");
                assert!(!self.has_moved(scene), "posed before everyone was listed");
                self.listed = true;
            }

            fn posed(&mut self, scene: &mut Scene, _: &Finished) {
                assert!(self.has_moved(scene), "it stood still, so this proves nothing");
            }
        }

        /// Nobody on the stage has been posed when a show lists, the stage's own character included: whatever comes
        /// of everyone being listed, all their poses can still follow.
        #[test]
        fn nobody_is_posed_before_everyone_is_listed() {
            let cpu = Cpu::new(false);
            let driver = lookdev::graph_driver(&cpu.content, KIND).expect("driver");
            let (pose, figure) = (driver.render_pose(), driver.render_figure());
            let plain = MeshHandle::from_raw(2);
            let town = TownMeshes {
                plants: Plant::ALL.map(|_| plain),
                mountains: lookdev::MOUNTAINS.map(|_| plain),
            };
            let bounds = [[-0.5, 0.0, -0.5], [0.5, 2.0, 0.5]];
            let mut scene = Scene::with_character(MeshHandle::from_raw(0), bounds, false);
            scene.spawn_look_dev(Shot::Hero, LookDev { town, fog_cards: None, pose, figure });
            scene.play_graph(driver, GraphShow::new(GraphScript::Stand));
            for _ in 0..10 {
                scene.step();
            }
            let character = scene.character();
            let before = scene.world().get::<RenderPose>(character).expect("drawn").clone();
            let mut show = Watching { character, before, listed: false };
            scene.animate(&cpu.content, 1.0, &mut show);
            assert!(show.listed);
        }

        #[test]
        fn graph_source_waits_never_block_the_frame_or_supersede_a_newer_read() {
            let mut cpu = Cpu::new(false);
            let file =
                std::env::temp_dir().join(format!("sapphire_stage_async_graph_{}.ron", std::process::id()));
            std::fs::write(&file, swing_document(8)).unwrap();
            let content = &mut cpu.content;
            let owner = GraphKey::playable(KIND);
            content.read_graphs_from(vec![(owner, file.clone())]);
            let held = &mut content.graphs[0].1;
            let generation = content.server.generation(&held.graph);
            // A read is in progress and no worker has sent its result.
            let (late, result) = mpsc::sync_channel(1);
            held.cooked = generation.wrapping_sub(2);
            held.pending = Some(PendingGraph { generation, result });
            assert!(!content.take_graph_changed());
            assert!(content.character_graph().is_err());
            assert!(!content.take_graph_changed());

            // A newer cook supersedes that job. Only this generation reads the corrected document.
            content.graphs[0].1.pending.as_mut().unwrap().generation = generation.wrapping_sub(1);
            for _ in 0..1000 {
                if content.take_graph_changed() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            std::fs::remove_file(file).unwrap();
            assert!(late.send(Some(swing_graph(2))).is_err());
            assert_eq!(decay_of(content.character_graph().unwrap()), 8);
            assert!(!content.take_graph_changed());
        }

        #[test]
        fn a_casts_clip_revision_advances_once_per_change() {
            let mut cpu = Cpu::new(true);
            let mut revision = SourceRevision::new();
            let mut frame = |cpu: &Cpu| {
                let graph = &cpu.content.graphs[0].1;
                cpu.content.cast_clips(&mut revision, &graph.graph, &graph.clips).version()
            };
            let pending = frame(&cpu);
            cpu.finish_clips();
            let ready = frame(&cpu);
            assert_ne!(pending, ready);
            assert_eq!(ready, frame(&cpu));
            cpu.remount(0.75);
            let edited = frame(&cpu);
            assert_ne!(ready, edited);
            assert_eq!(edited, frame(&cpu));
        }

        #[test]
        fn content_residency_at_generation_zero_invalidates_a_frozen_driver() {
            let mut cpu = Cpu::new(true);
            let mut driver = lookdev::graph_driver(&cpu.content, KIND).expect("driver");
            let ground = sapphire_ground::Ground::default();
            let input = GraphInput { ticks: 5.0, ..GraphInput::default() };
            let before_revision = {
                let before = cpu.content.character_clips();
                assert!(before.clip(OTHER_SWING).is_none());
                assert!(driver.pose_frame(&input, &before, Mat4::IDENTITY, &ground));
                assert!(!driver.pose_frame(&input, &before, Mat4::IDENTITY, &ground));
                before.version()
            };
            cpu.finish_clips();
            let revision = cpu.content.graph_versions();
            assert!(cpu.content.take_graph_changed(), "observing a revision must not acknowledge it");
            assert!(!cpu.content.take_graph_changed());
            let after = cpu.content.character_clips();
            assert!(after.version() > before_revision);
            assert_eq!(cpu.content.graph_versions(), revision);
            assert!(after.clip(OTHER_SWING).is_some());
            assert!(
                driver.pose_frame(&input, &after, Mat4::IDENTITY, &ground),
                "same clock must see first residency"
            );
            assert!(!driver.pose_frame(&input, &after, Mat4::IDENTITY, &ground));
        }

        #[test]
        fn content_membership_cannot_cancel_reload_for_frozen_and_forward_frames() {
            let mut cpu = Cpu::new(false);
            cpu.remount(2.0);
            assert!(
                cpu.content.graphs[0]
                    .1
                    .clips
                    .iter()
                    .all(|(_, clip)| cpu.content.server.generation(clip) == 1)
            );
            assert!(cpu.content.take_graph_changed());
            let mut driver = lookdev::graph_driver(&cpu.content, KIND).expect("driver");
            let ground = sapphire_ground::Ground::default();
            let input = GraphInput { ticks: 5.0, ..GraphInput::default() };
            let before_revision = cpu.content.character_clips().version();
            assert!(driver.pose_frame(&input, &cpu.content.character_clips(), Mat4::IDENTITY, &ground));
            let before = driver.pose_to_fit().model()[1].translation.x;
            cpu.remount(4.0);
            cpu.content.graphs[0].1.clips.retain(|(id, _)| *id == SWING);
            assert_eq!(cpu.content.server.generation(&cpu.content.graphs[0].1.clips[0].1), 2);
            assert!(cpu.content.graph_versions() > before_revision, "old sums: 1+1 and 2");
            assert!(cpu.content.take_graph_changed(), "graph_versions must not consume the change");
            assert!(!cpu.content.take_graph_changed());
            let after = cpu.content.character_clips();
            assert!(driver.pose_frame(&input, &after, Mat4::IDENTITY, &ground));
            assert!(!driver.pose_frame(&input, &after, Mat4::IDENTITY, &ground));
            for tick in 6..=35 {
                assert!(driver.pose_frame(
                    &GraphInput { ticks: f64::from(tick), ..input },
                    &after,
                    Mat4::IDENTITY,
                    &ground
                ));
            }
            assert!(
                driver.pose_to_fit().model()[1].translation.x > before + 0.5,
                "forward frames must sample the changed clip through the same driver"
            );
        }
    }

    /// A texture cooked as a tail and levels, for [`split_texture_pack`].
    const SPLIT: AssetId = AssetId::from_bytes([0x65; 16]);
    /// The material that binds [`SPLIT`].
    const SPLIT_MATERIAL: AssetId = AssetId::from_bytes([0x66; 16]);

    /// Each level of an RGBA8 texture of `shades.len()` levels, square, level `l` all `shades[l]` red.
    fn split_levels(shades: &[u8]) -> Vec<Vec<u8>> {
        let side = 1u32 << (shades.len() - 1);
        (0..shades.len())
            .map(|level| [shades[level], 0, 0, 255].repeat(((side >> level) as usize).pow(2)))
            .collect()
    }

    /// A pack with the mannequin character drawn through a material that binds [`SPLIT`], cooked as a tail
    /// and `above` levels above it, its levels [`split_levels`]`(shades)`.
    fn split_texture_pack(shades: &[u8], above: u32) -> Vec<u8> {
        write_pack(split_texture_assets(shades, above)).expect("a pack")
    }

    /// What [`split_texture_pack`] packs.
    fn split_texture_assets(shades: &[u8], above: u32) -> Vec<PackAsset> {
        use sapphire_assets::mesh::SlotMaterial;
        use sapphire_assets::texture::{Texture, TextureDesc, TextureFormat};
        let levels = split_levels(shades);
        let side = 1u32 << (shades.len() - 1);
        let format = TextureFormat::Rgba8UnormSrgb;
        let desc = TextureDesc {
            format,
            width: side >> above,
            height: side >> above,
            mip_level_count: shades.len() as u32 - above,
            swizzle: Swizzle::IDENTITY,
        };
        let tail = TextureTail {
            texture: Texture { desc, levels: levels[above as usize..].iter().map(Vec::as_slice).collect() },
            above,
        };
        let mut assets = vec![packed(SPLIT, AssetKind::Texture, &tail.to_ktx2().expect("a tail"))];
        for level in 0..above {
            let (width, data) = (side >> level, levels[level as usize].clone());
            let level = TextureLevel {
                texture: SPLIT,
                level,
                format: format.vk_format(),
                width,
                height: width,
                data,
            };
            let id = TextureLevel::id(SPLIT, level.level);
            assets.push(packed_with(
                id,
                AssetKind::TextureLevel,
                &level.to_cooked().expect("cooked"),
                vec![SPLIT],
            ));
        }
        let swizzles = [Swizzle::IDENTITY; AnimeCharacterMaterial::TEXTURE_SLOTS.len()];
        let document =
            AnimeCharacterMaterial { base_color_map: Some(SPLIT), ..AnimeCharacterMaterial::default() };
        let material = Material::from_document(&document, &swizzles).expect("a valid material");
        assets.push(packed_with(
            SPLIT_MATERIAL,
            AssetKind::Material,
            &material.to_cooked().expect("cooked"),
            vec![SPLIT],
        ));
        let mut mesh = triangle(0.0);
        mesh.materials[0].material = SlotMaterial::Asset(SPLIT_MATERIAL);
        let bytes = mesh.to_cooked().expect("cooked");
        assets.push(packed_with(MESH, AssetKind::Mesh, &bytes, vec![SPLIT_MATERIAL]));
        assets
    }

    impl Stage {
        /// The character alone over a pack of [`split_texture_pack`].
        fn split_texture(shades: &[u8], above: u32) -> Self {
            let pack = split_texture_pack(shades, above);
            Self::over_pack_with(pack, |_, _, _, mesh, bounds| Scene::with_character(mesh, bounds, false))
        }

        /// [`SPLIT`]'s top on the renderer, and its tail's.
        fn split_top(&self) -> (u32, u32) {
            self.content.texture_top(SPLIT).expect("on the renderer")
        }

        /// Every level [`SPLIT`] holds on the GPU, read back.
        fn split_on_gpu(&self) -> Vec<Vec<u8>> {
            let texture = self.content.gpu.textures[&SPLIT].object.texture();
            let device = self.gpu.device();
            let mut encoder = device.create_command_encoder(&Default::default());
            let mut buffers = Vec::new();
            for level in 0..texture.mip_level_count() {
                let side = (texture.width() >> level).max(1);
                let padded = (side * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
                let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                    label: None,
                    size: u64::from(padded * side),
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                encoder.copy_texture_to_buffer(
                    wgpu::TexelCopyTextureInfo {
                        texture,
                        mip_level: level,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::TexelCopyBufferInfo {
                        buffer: &buffer,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(padded),
                            rows_per_image: Some(side),
                        },
                    },
                    wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
                );
                buffers.push((buffer, side as usize * 4, padded as usize));
            }
            self.gpu.queue().submit([encoder.finish()]);
            for (buffer, ..) in &buffers {
                buffer.map_async(wgpu::MapMode::Read, .., |result| result.expect("map"));
            }
            device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
            buffers
                .iter()
                .map(|(buffer, row, padded)| {
                    let mapped = buffer.get_mapped_range(..).expect("mapped");
                    mapped.chunks(*padded).flat_map(|line| &line[..*row]).copied().collect()
                })
                .collect()
        }

        /// The pack re-cooked as `pack`, as a watched file hands it over.
        fn recook_as(&mut self, pack: Vec<u8>) {
            self.source.insert(PACK, pack);
            self.content.remount(PACK).expect("the new pack");
        }

        /// The pack re-cooked as `pack`, as live link pushes it.
        #[cfg(feature = "dev")]
        fn push_as(&mut self, pack: Vec<u8>) {
            use sapphire_livelink::{Client, LinkMode, LiveLink, Push};
            let mode = LinkMode::Listen(([127, 0, 0, 1], 0).into());
            let link = LiveLink::start(mode, self.content.live_packs()).expect("a link");
            let address = link.address();
            let tool = std::thread::spawn(move || {
                Client::connect(address).expect("a device").push_pack(PACK, &pack).expect("the new pack")
            });
            while !tool.is_finished() {
                match link.poll() {
                    Some(Push::Pack { pack, reply }) => {
                        let outcome = self.content.apply_pack(pack).expect("the new pack");
                        reply.reply(sapphire_livelink::protocol::ReplyBody::PackApplied(outcome));
                    }
                    Some(_) => panic!("the tool only pushes a pack"),
                    None => std::thread::sleep(std::time::Duration::from_millis(1)),
                }
            }
            tool.join().expect("the tool");
        }
    }

    /// A level a cook left out keeps its texture under it; the cook that brings it back, the tail as it was, raises it.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_texture_level_mended_alone_raises_its_texture() {
        texture_level_mended_by(Stage::recook_as);
    }

    /// The same, the later cook pushed over live link rather than read from its file.
    #[cfg(feature = "dev")]
    #[test]
    #[ignore = "needs a GPU"]
    fn a_texture_level_mended_by_a_push_raises_its_texture() {
        texture_level_mended_by(Stage::push_as);
    }

    fn texture_level_mended_by(land: impl Fn(&mut Stage, Vec<u8>)) {
        let shades = [10, 20, 30, 40];
        let without = |level| {
            let whole = split_texture_assets(&shades, 2);
            let left = whole.into_iter().filter(|asset| asset.id != TextureLevel::id(SPLIT, level));
            write_pack(left.collect()).expect("a pack")
        };
        let mut stage = Stage::split_texture(&shades, 2);
        stage.content.set_texture_streaming(true);
        stage.recook_as(without(0));
        stage.content.want_texture_top(SPLIT, Some(0));
        stage.frames_until(|stage| stage.split_top() == (1, 2));
        for _ in 0..3 {
            stage.frame();
        }
        assert_eq!(stage.split_top(), (1, 2), "level 0 is in no pack");
        land(&mut stage, split_texture_pack(&shades, 2));
        stage.frames_until(|stage| stage.split_top() == (0, 2));
    }

    /// The same, the level in the first pack's table but its block corrupt: the repaired copy has the same table.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_texture_level_in_a_repaired_copy_of_its_pack_raises_its_texture() {
        use sapphire_assets::pack::PackReader;
        let shades = [10, 20, 30, 40];
        let whole = split_texture_pack(&shades, 2);
        let mut bad = whole.clone();
        let reader = PackReader::new(&whole).expect("a pack");
        let level = reader.toc().find(TextureLevel::id(SPLIT, 0)).expect("held");
        bad[reader.toc().blocks(level)[0].offset as usize] ^= 1;
        let mut stage =
            Stage::over_pack_with(bad, |_, _, _, mesh, bounds| Scene::with_character(mesh, bounds, false));
        stage.content.set_texture_streaming(true);
        stage.content.want_texture_top(SPLIT, Some(0));
        stage.frames_until(|stage| stage.split_top() == (1, 2));
        for _ in 0..3 {
            stage.frame();
        }
        assert_eq!(stage.split_top(), (1, 2), "level 0 is corrupt");
        stage.recook_as(whole);
        stage.frames_until(|stage| stage.split_top() == (0, 2));
    }

    /// The same, the level in a pack mounted later.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_texture_level_in_a_pack_mounted_later_raises_its_texture() {
        texture_level_mended_by(|stage, whole| {
            use sapphire_assets::pack::PackReader;
            let id = TextureLevel::id(SPLIT, 0);
            let bytes = PackReader::new(&whole).expect("a pack").read(id).expect("the level");
            let level = packed_with(id, AssetKind::TextureLevel, &bytes, vec![SPLIT]);
            stage.source.insert("levels", write_pack(vec![level]).expect("a pack"));
            stage.content.mount_pack("levels").expect("mounts");
        });
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn holding_only_a_costume_raises_its_inherited_texture() {
        let mut stage = Stage::split_texture(&[10, 20, 30, 40], 2);
        let costume = Variant { base: MESH, materials: Vec::new(), hidden: Vec::new(), attached: Vec::new() };
        let asset = packed_with(LOOK, AssetKind::Variant, &costume.to_cooked().unwrap(), vec![MESH]);
        stage.source.insert("costume", write_pack(vec![asset]).unwrap());
        stage.content.mount_pack("costume").unwrap();
        let _look = stage.content.hold::<Variant>(LOOK, &mut stage.renderer, &stage.gpu).unwrap();
        let mesh = stage.content.gpu.variants[&LOOK].object;
        stage.content.set_texture_streaming(true);
        assert_eq!(stage.split_top(), (2, 2));
        stage.content.keep_textures_whole([mesh]);
        stage.frames_until(|stage| stage.split_top() == (0, 2));
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn an_obsolete_tail_unload_preserves_the_new_slots_plan() {
        let mut stage = Stage::split_texture(&[10, 20, 30, 40], 2);
        stage.content.set_texture_streaming(true);
        stage.content.want_texture_top(SPLIT, Some(0));
        stage.frames_until(|stage| stage.split_top() == (0, 2));
        let before = stage.content.texture_levels().collect::<Vec<_>>();
        assert!(!before.is_empty());
        let gpu = &mut stage.content.gpu;
        let stale = gpu.meshes[&MESH].slot;
        let current = gpu.textures[&SPLIT].slot;
        gpu.unload(Unloaded { id: SPLIT, kind: AssetKind::Texture, slot: stale });
        assert_eq!(stage.content.texture_levels().collect::<Vec<_>>(), before);
        stage.content.gpu.unload(Unloaded { id: SPLIT, kind: AssetKind::Texture, slot: current });
        assert!(stage.content.texture_top(SPLIT).is_none());
    }

    /// Levels let go of while they load can't be unloaded yet, so they still arrive. Wanted again as they do, they
    /// raise the texture without having been asked for again, and a later lower must still give them back: kept, the
    /// server counts them against the pool with nothing drawn from them.
    #[test]
    #[ignore = "needs a GPU"]
    fn levels_let_go_of_while_loading_and_wanted_as_they_land_go_back_at_the_next_lower() {
        let mut stage = Stage::split_texture(&[10, 20, 30, 40], 2);
        stage.content.set_texture_streaming(true);
        let held = stage.content.server.in_use(AssetKind::Texture);
        // Asked for, and let go of before the server has applied either read.
        stage.content.want_texture_top(SPLIT, Some(0));
        stage.frame();
        stage.content.want_texture_top(SPLIT, Some(2));
        let content = &mut stage.content;
        content.gpu.follow_levels(&mut content.server, &mut stage.renderer, false);
        assert!(stage.content.gpu.levels.waiting().is_empty(), "both let go of");
        while stage.content.server.wait(std::time::Duration::from_secs(10)) {}
        // Wanted again in the frame that uploads them.
        stage.content.want_texture_top(SPLIT, Some(0));
        stage.frames_until(|stage| stage.split_top() == (0, 2));
        stage.content.want_texture_top(SPLIT, Some(2));
        stage.frames_until(|stage| stage.split_top() == (2, 2));
        stage.frame();
        for level in 0..2 {
            assert!(
                !stage.content.server.is_resident(TextureLevel::id(SPLIT, level)),
                "level {level} went back"
            );
        }
        assert_eq!(stage.content.server.in_use(AssetKind::Texture), held);
    }

    /// M5 M4: a material is ready, and draws, once its texture's tail is, and the stage raises the texture to
    /// whole as its levels load, which it asked for. Hot reload writes a changed tail and a changed level
    /// in place, and a chain that grows makes a new texture, which rises in turn. A texture asked to a top
    /// lowers to it, and its dropped levels go back to the server; asked back, it rises again.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_split_texture_rises_whole_and_reloads_in_place() {
        split_texture_rises_whole_and_reloads_in_place(false);
    }

    /// A tier's top is for the textures whose kind allows one (M6 W16b): Desktop-Low takes the impostor atlases
    /// from half the desktop cook's side (`scene::zone_tests`' `a_tier_change_takes_the_impostor_atlases_…`), but a
    /// material's texture split the same way, a tail and the level above it, keeps its top there and on every tier.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_tier_top_leaves_a_texture_that_isnt_an_atlas_whole() {
        use sapphire_render::quality::{TierId, TierTable};
        let mut stage = Stage::split_texture(&[10, 20, 30], 1);
        stage.frames_until(|stage| stage.split_top() == (0, 1));
        let tiers = TierTable::shipped();
        for tier in [TierId::DesktopLow, TierId::MobileLow, TierId::DesktopHigh] {
            stage.content.set_tier(tiers.get(tier));
            for _ in 0..8 {
                stage.frame();
            }
            assert_eq!(stage.split_top(), (0, 1), "{tier}: whole");
            assert!(stage.content.server.is_resident(TextureLevel::id(SPLIT, 0)), "{tier}: its level held");
        }
    }

    /// The same, streaming, the texture asked whole (M6 J4): the streamer's own walk, with its raises staged on IO
    /// workers, takes every path outside the plan here (a new version of a level come, a reshape, an ask to 2 and
    /// back to whole, a level's and a tail's unload, an unbound texture's removal) to the same tops and the same
    /// levels on the GPU. The views read nothing here, so the ask is never let go.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_split_texture_streamed_rises_whole_and_reloads_in_place() {
        split_texture_rises_whole_and_reloads_in_place(true);
    }

    fn split_texture_rises_whole_and_reloads_in_place(streaming: bool) {
        let shades = [10, 20, 30, 40];
        let mut stage = Stage::split_texture(&shades, 2);
        assert_eq!(stage.split_top(), (2, 2), "the material came with its texture's tail alone");
        assert!(!stage.content.server.is_resident(TextureLevel::id(SPLIT, 1)));
        // Streaming, the views read nothing here, so an ask holds it whole.
        let whole_ask = streaming.then_some(0);
        if streaming {
            stage.content.set_texture_streaming(true);
            stage.content.want_texture_top(SPLIT, whole_ask);
        }
        let tail_bytes = stage.content.texture_bytes();
        stage.frames_until(|stage| stage.split_top() == (0, 2));
        assert_eq!(stage.split_on_gpu(), split_levels(&shades), "whole, as cooked");
        assert_eq!(stage.content.texture_bytes(), tail_bytes + 4 * (8 * 8 + 4 * 4));

        if streaming {
            stage.frame();
            let stats = stage.content.texture_streaming_stats();
            assert_eq!(stats.walked, 1);
        }

        // A changed level: written over in place.
        let shades = [11, 20, 30, 40];
        stage.recook_as(split_texture_pack(&shades, 2));
        stage.frames_until(|stage| stage.split_on_gpu() == split_levels(&shades));
        assert_eq!(stage.split_top(), (0, 2), "never lowered");

        // A changed tail of the same shape: written in place, keeping the levels above.
        let shades = [11, 20, 31, 41];
        stage.recook_as(split_texture_pack(&shades, 2));
        stage.frames_until(|stage| stage.split_on_gpu() == split_levels(&shades));
        assert_eq!(stage.split_top(), (0, 2), "never lowered");

        // A chain that grows: a new texture from its new tail, raised whole as its levels come.
        let shades = [5, 11, 20, 31, 41];
        stage.recook_as(split_texture_pack(&shades, 3));
        stage.frames_until(|stage| {
            stage.split_top() == (0, 3) && stage.split_on_gpu() == split_levels(&shades)
        });
        let whole = stage.content.texture_bytes();

        // Lowered when asked, its levels given back; then whole again.
        stage.content.want_texture_top(SPLIT, Some(2));
        if streaming {
            stage.frames_until(|stage| stage.split_top() == (2, 3));
        } else {
            stage.frame();
        }
        assert_eq!(stage.split_top(), (2, 3));
        assert_eq!(stage.split_on_gpu(), split_levels(&shades)[2..]);
        for level in 0..2 {
            assert!(
                !stage.content.server.is_resident(TextureLevel::id(SPLIT, level)),
                "level {level} went back"
            );
        }
        assert!(stage.content.server.is_resident(TextureLevel::id(SPLIT, 2)));
        if streaming {
            stage.frame();
            let stats = stage.content.texture_streaming_stats();
            assert_eq!(stats.walked, 1);
        }
        stage.content.want_texture_top(SPLIT, whole_ask);
        stage.frames_until(|stage| stage.split_top() == (0, 3));
        assert_eq!(stage.split_on_gpu(), split_levels(&shades));
        assert_eq!(stage.content.texture_bytes(), whole);

        // Its material and its pack's entries go, as a trip's last zone's do (M5 M6): the texture lowers to
        // its tail, which gives its levels back to the server, and then the tail goes, leaving nothing held.
        let bytes = triangle(0.0).to_cooked().expect("cooked");
        stage.recook_as(write_pack(vec![packed(MESH, AssetKind::Mesh, &bytes)]).expect("a pack"));
        stage.frames_until(|stage| stage.content.texture_top(SPLIT).is_none());
        assert!(!stage.content.server.is_resident(SPLIT));
        for level in 0..3 {
            assert!(!stage.content.server.is_resident(TextureLevel::id(SPLIT, level)), "level {level} went");
        }
        assert_eq!(
            stage.content.texture_bytes(),
            whole - 4 * (16 * 16 + 8 * 8 + 4 * 4 + 2 * 2 + 1),
            "all of it"
        );
    }

    /// The streamed textures' side, and the levels above their 4 × 4 tails.
    const STREAMED_SIDE: u32 = 128;
    const STREAMED_ABOVE: u32 = 5;

    /// The textures [`streamed_pack`] holds.
    fn streamed(index: u8) -> AssetId {
        AssetId::from_bytes([0x70 + index; 16])
    }

    /// Bytes an RGBA8 [`STREAMED_SIDE`] texture holds with its top at `top`.
    fn streamed_bytes(top: u32) -> u64 {
        (top..=STREAMED_SIDE.ilog2()).map(|level| 4 * u64::from((STREAMED_SIDE >> level).pow(2))).sum()
    }

    /// [`streamed_pack`]'s texture `strip` as cooked: its tail's KTX2 file and each level above it, finest first.
    fn streamed_cooked(strip: u8) -> (Vec<u8>, Vec<Vec<u8>>) {
        use sapphire_assets::texture::{Texture, TextureDesc, TextureFormat};
        let format = TextureFormat::Rgba8UnormSrgb;
        let texture = streamed(strip);
        let shades: Vec<u8> =
            (0..=STREAMED_SIDE.ilog2()).map(|level| 30 + 20 * level as u8 + strip).collect();
        let levels = split_levels(&shades);
        let tail_side = STREAMED_SIDE >> STREAMED_ABOVE;
        let desc = TextureDesc {
            format,
            width: tail_side,
            height: tail_side,
            mip_level_count: levels.len() as u32 - STREAMED_ABOVE,
            swizzle: Swizzle::IDENTITY,
        };
        let tail = TextureTail {
            texture: Texture {
                desc,
                levels: levels[STREAMED_ABOVE as usize..].iter().map(Vec::as_slice).collect(),
            },
            above: STREAMED_ABOVE,
        };
        let above = (0..STREAMED_ABOVE)
            .map(|level| {
                let width = STREAMED_SIDE >> level;
                let data = levels[level as usize].clone();
                TextureLevel { texture, level, format: format.vk_format(), width, height: width, data }
                    .to_cooked()
                    .expect("cooked")
                    .to_vec()
            })
            .collect();
        (tail.to_ktx2().expect("a tail"), above)
    }

    /// A pack whose character is a quad of three strips, each drawn through a material without an outline
    /// that binds its own texture as its base colour, cooked as a tail and [`STREAMED_ABOVE`] levels.
    fn streamed_pack() -> Vec<u8> {
        streamed_strips(3)
    }

    fn streamed_strips(count: u8) -> Vec<u8> {
        use sapphire_assets::material::Outline;
        use sapphire_assets::mesh::SlotMaterial;
        let mut assets = Vec::new();
        let (mut vertices, mut indices, mut submeshes, mut slots) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for strip in 0..count {
            let texture = streamed(strip);
            let (tail, levels) = streamed_cooked(strip);
            assets.push(packed(texture, AssetKind::Texture, &tail));
            for (level, bytes) in (0..).zip(&levels) {
                let id = TextureLevel::id(texture, level);
                assets.push(packed_with(id, AssetKind::TextureLevel, bytes, vec![texture]));
            }
            let swizzles = [Swizzle::IDENTITY; AnimeCharacterMaterial::TEXTURE_SLOTS.len()];
            let document = AnimeCharacterMaterial {
                base_color_map: Some(texture),
                outline: Outline { width: 0.0, ..Outline::default() },
                ..AnimeCharacterMaterial::default()
            };
            let material = Material::from_document(&document, &swizzles).expect("a valid material");
            let material_id = AssetId::from_bytes([0xc0 + strip; 16]);
            let bytes = material.to_cooked().expect("cooked");
            assets.push(packed_with(material_id, AssetKind::Material, &bytes, vec![texture]));
            // A strip of a 2 m square, its texture once across it.
            let x = -1.0 + 2.0 * f32::from(strip) / f32::from(count);
            let first = vertices.len() as u32;
            for (dx, y, u, v) in [
                (0.0, 0.0, 0.0, 1.0),
                (2.0 / f32::from(count), 0.0, 1.0, 1.0),
                (2.0 / f32::from(count), 2.0, 1.0, 0.0),
                (0.0, 2.0, 0.0, 0.0),
            ] {
                vertices.push(Vertex {
                    position: [x + dx, y, 0.0],
                    normal: [0.0, 0.0, 1.0],
                    outline_normal: [0.0, 0.0, 1.0],
                    uv: [u, v],
                    color: VERTEX_COLOR_NEUTRAL,
                    flags: VertexFlags::NONE,
                });
            }
            submeshes.push(Submesh {
                first_index: indices.len() as u32,
                index_count: 6,
                material: u32::from(strip),
            });
            indices.extend([0, 1, 2, 0, 2, 3].map(|index| first + index));
            let mut slot = MaterialSlot::embedded(format!("strip {strip}"), material);
            slot.material = SlotMaterial::Asset(material_id);
            slots.push(slot);
        }
        let mesh = Mesh::from_vertices(&vertices, indices, submeshes, slots, PositionFormat::Unorm16);
        let materials = (0..count).map(|strip| AssetId::from_bytes([0xc0 + strip; 16])).collect();
        assets.push(packed_with(MESH, AssetKind::Mesh, &mesh.to_cooked().expect("cooked"), materials));
        write_pack(assets).expect("a pack")
    }

    impl Stage {
        /// The stage's counters against each texture's state: what's in debt, the worst debt, the textures
        /// and the bytes held, as [`TextureLevels`]'s states say.
        fn check_streaming_counters(&self) -> TextureStreamingStats {
            let stats = self.content.texture_streaming_stats();
            let states: Vec<TextureLevelState> =
                self.content.texture_levels().map(|(_, state)| state).collect();
            assert_eq!(stats.textures as usize, states.len());
            let in_debt = states.iter().filter(|state| state.resident > state.wanted).count();
            assert_eq!(stats.in_debt as usize, in_debt, "{states:?}");
            assert_eq!(stats.worst_debt, states.iter().map(|state| state.debt).max().unwrap_or(0));
            // Each texture in debt is an open wait, of one kind or the other.
            let (waits, pool) = (stats.waits, stats.pool_waits);
            assert_eq!(waits.open + pool.open, stats.in_debt, "{stats:?}");
            assert_eq!(waits.longest_open.max(pool.longest_open), stats.worst_debt);
            assert_eq!(stats.tails, 3 * streamed_bytes(STREAMED_ABOVE));
            // Nothing's on its way between frames once settled, so what's held is what's on the GPU.
            let on_gpu: u64 = states.iter().map(|state| streamed_bytes(state.resident)).sum();
            assert!(stats.resident >= on_gpu, "{stats:?}");
            stats
        }
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn smaller_texture_pools_wait_for_bounded_lowers() {
        use sapphire_render::quality::{TierId, TierTable};
        let mut tier = TierTable::shipped().get(TierId::MobileLow).clone();
        tier.texture_pool_mib = 1;
        for count in [31, 32, 33, 40] {
            let mut stage = Stage::over_pack_with(streamed_strips(count), |content, _, _, mesh, bounds| {
                content.keep_textures_whole([mesh]);
                Scene::with_character(mesh, bounds, false)
            });
            let content = &mut stage.content;
            content.set_texture_streaming(true);
            let original = content.server.budgets().resident(AssetKind::Texture);
            for preparing in [false, true] {
                content.update(&mut stage.renderer, &stage.gpu);
                content.finish_texture_levels(&mut stage.renderer, &stage.gpu);
                assert_eq!(content.texture_bytes(), u64::from(count) * streamed_bytes(0));
                let target = if preparing {
                    assert!(!content.prepare_tier_pool(Some(&tier)));
                    1 << 20
                } else {
                    content.set_texture_pool(Some(1 << 19));
                    1 << 19
                };
                content.open_textures_as_arrival();
                for step in 0..4 {
                    let before = content.texture_levels().filter(|(_, state)| state.resident == 0).count();
                    content.update(&mut stage.renderer, &stage.gpu);
                    let stats = content.texture_streaming_stats();
                    let after = content.texture_levels().filter(|(_, state)| state.resident == 0).count();
                    assert!(before.saturating_sub(after) <= crate::texture_levels::MAX_LOWERS);
                    let server = &content.server;
                    assert_eq!(stats.pool, server.budgets().resident(AssetKind::Texture));
                    assert!(stats.resident <= stats.pool && content.texture_bytes() <= stats.pool);
                    assert!(server.in_use(AssetKind::Texture) <= stats.pool);
                    assert_eq!(stats.tails_over_pool, 0);
                    if step == 0 && (count == 40 || !preparing && count == 33) {
                        assert_eq!(stats.pool, original);
                        assert_eq!(stats.pending_pool, Some(target));
                        assert!(stats.lowers_waiting > 0);
                        assert_eq!(stats.started, 0);
                    }
                    if preparing && content.prepare_tier_pool(Some(&tier)) {
                        content.set_tier(&tier);
                    }
                    if content.texture_streaming_stats().pending_pool.is_none() {
                        break;
                    }
                }
                assert_eq!(content.texture_streaming_stats().pool, target);
                content.end_texture_arrival();
                if !preparing {
                    content.set_texture_pool(None);
                    assert_eq!(content.texture_streaming_stats().pool, original);
                }
            }
            content.set_texture_streaming(false);
            content.set_texture_pool(Some(1 << 23));
            content.set_tier(&tier);
            assert_eq!(content.server.budgets().resident(AssetKind::Texture), 1 << 23);
            content.set_texture_pool(None);
            assert_eq!(content.server.budgets().resident(AssetKind::Texture), 1 << 20);
        }
    }

    /// m5-plan M5: with streaming on, a pool too small for what the views read holds: what the textures
    /// hold never passes it, and what it can't afford is debt, counted. A larger pool pays the debt; the
    /// mesh held whole (the party, a framed character) rises whole; streaming off wants every texture whole.
    #[test]
    #[ignore = "needs a GPU"]
    fn the_streamer_keeps_to_its_pool_and_counts_its_debt() {
        let mut character = None;
        let mut stage = Stage::over_pack_with(streamed_pack(), |_, _, _, mesh, bounds| {
            character = Some(mesh);
            Scene::with_character(mesh, bounds, false)
        });
        let character = character.expect("the character");
        // The pool is the asset server's count of it (M5 Z2): each tail as its KTX2 file and each level as its
        // cooked file, their headers and envelopes too, not the bytes the GPU holds. Room beside the tails as the
        // server counts them for one texture's 8 × 8 level and half another's.
        let (tail_file, level_files) = streamed_cooked(0);
        let (tails_counted, level_4_file) = (3 * tail_file.len() as u64, level_files[4].len() as u64);
        let pool = tails_counted + level_4_file * 3 / 2;
        stage.content.set_texture_pool(Some(pool));
        stage.content.set_texture_streaming(true);
        let (mut raised, mut lowered) = (0, 0);
        for _ in 0..200 {
            stage.frame();
            let stats = stage.check_streaming_counters();
            assert!(stats.streaming && stats.pool == pool);
            let in_use = stage.content.server.in_use(AssetKind::Texture);
            assert!(
                in_use <= pool,
                "the pool is hard as the server counts it: {in_use} of {pool}, {stats:?}"
            );
            (raised, lowered) = (raised + stats.levels_raised, lowered + stats.levels_lowered);
        }
        let stats = stage.content.texture_streaming_stats();
        let states: Vec<_> = stage.content.texture_levels().collect();
        assert!(
            states.iter().all(|(_, state)| state.wanted < 4),
            "the views read finer than the pool: {states:?}"
        );
        assert!(stats.in_debt >= 2 && stats.over_pool >= 2, "{stats:?}");
        assert!(stats.worst_debt >= 190, "debt the pool keeps is never paid: {stats:?}");
        assert!(
            stats.pool_waits.open >= 2 && stats.pool_waits.longest_open >= 190,
            "the pool's waits: {stats:?}"
        );
        assert!(raised > 0, "raised {raised}, lowered {lowered}");
        // Exactly one level fits: one texture holds its 8 × 8 level, and the server holds the tails and it.
        let above_tail: Vec<_> = states.iter().filter(|(_, state)| state.resident < state.tail).collect();
        assert!(
            above_tail.len() == 1 && above_tail[0].1.resident == 4,
            "one level in the pool's room: {states:?}"
        );
        assert_eq!(stage.content.server.in_use(AssetKind::Texture), tails_counted + level_4_file);

        // A pool with room: every texture rises to what the views read, and the debt's paid. It holds the three
        // whole as the server counts them, so the character held whole below fits too.
        let whole_counted = 3 * level_files.iter().map(|file| file.len() as u64).sum::<u64>() + tails_counted;
        stage.content.set_texture_pool(Some(whole_counted));
        stage.content.set_texture_streaming(true);
        stage.frames_until(|stage| stage.content.texture_streaming_stats().in_debt == 0);
        let stats = stage.check_streaming_counters();
        assert_eq!((stats.over_pool, stats.worst_debt), (0, 0));
        assert!(stats.pool_waits.completed() >= 2, "the pool's waits end once it has room: {stats:?}");
        for (id, state) in stage.content.texture_levels() {
            assert_eq!(state.resident, state.wanted, "{id}");
            assert!(state.wanted > 0, "{id}: a 32-pixel view never reads a 128-texel texture whole");
        }
        // Settled, the content's update, the streamer's choosing in it, allocates nothing (rule R6).
        assert!(sapphire_core::alloc::is_installed());
        for _ in 0..30 {
            let ((), counts) = sapphire_core::alloc::count_in_scope(|| {
                stage.content.update(&mut stage.renderer, &stage.gpu);
            });
            if sapphire_core::alloc::PER_THREAD_COUNTS {
                assert_eq!(counts.allocations, 0, "{counts:?}");
            }
            stage.frame();
        }

        // Held whole: every texture the character draws rises to level 0, first.
        stage.content.keep_textures_whole([character]);
        stage.frames_until(|stage| stage.content.texture_levels().all(|(_, state)| state.resident == 0));
        assert_eq!(stage.check_streaming_counters().held_whole, 3);

        // Let go, they ease back to what the views read, once the lazy lowering's wait is over: on M5's schedule
        // (M6 J4c's arm), since the pool's own keeps them while the pool has room (`texture_levels`' tests).
        stage.content.set_texture_lowers(TextureLowers::Lazy);
        stage.content.keep_textures_whole([]);
        stage.frame();
        assert!(stage.content.texture_levels().all(|(_, state)| state.resident == 0), "never at once");
        stage.frames_until(|stage| stage.content.texture_levels().all(|(_, state)| state.resident > 0));

        // Off, as captures run: every texture whole, the stand-in's policy.
        stage.content.set_texture_streaming(false);
        stage.frames_until(|stage| stage.content.texture_levels().all(|(_, state)| state.resident == 0));
        let stats = stage.content.texture_streaming_stats();
        assert!(!stats.streaming);
        assert_eq!((stats.wanted, stats.pool, stats.lowers_waiting), (0, 0, 0));
        assert_eq!(stats.resident, 3 * streamed_bytes(0));
        stage.content.set_texture_streaming(true);
        stage.frame();
        assert!(stage.content.texture_streaming_stats().wanted > 0);
    }

    /// m5-plan M5: a frame's work is bounded by counts, not by a clock. With a raise budget smaller than any
    /// level, each frame raises one texture and starts one at most (the first always goes), lowers no more
    /// than `MAX_LOWERS`, and the streamer still pays its debt, a texture a frame.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_frames_raises_and_starts_keep_to_the_tiers_budget() {
        let mut stage = Stage::over_pack_with(streamed_pack(), |_, _, _, mesh, bounds| {
            Scene::with_character(mesh, bounds, false)
        });
        stage.content.set_texture_pool(Some(3 * streamed_bytes(0)));
        stage.content.texture_raise = 1;
        stage.content.set_texture_streaming(true);
        // Paid once every texture is estimated (needed finer than its tail) and holds what it needs: until the
        // views first read a texture it needs its tail and isn't in debt (M5 Z2), so the first frame owes nothing.
        let paid = |stage: &Stage| {
            stage
                .content
                .texture_levels()
                .all(|(_, state)| state.wanted < state.tail && state.resident == state.wanted)
        };
        let (mut raises, mut frames) = (0, 0);
        while !paid(&stage) {
            stage.frame();
            frames += 1;
            assert!(frames < 200, "the debt is never paid");
            let stats = stage.content.texture_streaming_stats();
            if frames == 1 {
                assert_eq!(stats.in_debt, 0, "no texture is in debt before its first estimate: {stats:?}");
            }
            let mips = stage.renderer.stats().mip_streaming;
            assert_eq!(mips.budget, 1, "the stage hands the renderer its budget");
            assert!(mips.raises <= 1, "one raise a frame past the budget: {mips:?}");
            assert!(stats.started <= 1, "one start a frame past the budget: {stats:?}");
            assert!(mips.lowers as usize <= crate::texture_levels::MAX_LOWERS, "{mips:?}");
            raises += mips.raises;
        }
        assert!(raises >= 3, "each texture rose, one a frame: {raises} in {frames} frames");
    }
}

#[cfg(test)]
mod presentation_tests {
    use super::*;

    #[test]
    fn equal_digests_keep_distinct_presentations_and_legacy_needs_a_unique_match() {
        let a = AssetId::from_bytes([1; 16]);
        let b = AssetId::from_bytes([2; 16]);
        let load = |id| Ok((Arc::new(id), 42));
        for (first, second) in [(a, b), (b, a)] {
            let requests = [(Some(first), 42), (Some(second), 42), (None, 42)];
            let result = resolve_presentations("dialogue", &requests, &[a], load).unwrap();
            assert_eq!((*result[0], *result[1], *result[2]), (first, second, a));
            let error = resolve_presentations("dialogue", &requests, &[first, second], load).unwrap_err();
            assert!(error.to_string().contains("ambiguous"));
            assert!(error.to_string().contains(&first.to_string()));
            assert!(error.to_string().contains(&second.to_string()));
        }
        assert!(resolve_presentations("timeline", &[(Some(b), 9)], &[], load).is_err());
        assert!(resolve_presentations("timeline", &[(None, 42)], &[], load).is_err());
    }
}

#[cfg(test)]
mod source_revision_tests {
    use super::*;

    fn id(index: u8) -> AssetId {
        AssetId::from_bytes([index; 16])
    }
    fn graph() -> SourceStamp {
        (id(1), 0, true)
    }

    #[test]
    fn membership_changes_cannot_cancel_a_reload_generation() {
        let clock = Cell::new(0);
        let mut view = SourceRevision::new();
        let before = view.observe(graph(), [(id(2), 1, true), (id(3), 1, true)].into_iter(), &clock);
        let after = view.observe(graph(), [(id(2), 2, true)].into_iter(), &clock);
        assert!(after > before, "the old generation sums were both two");
        assert_eq!(view.observe(graph(), [(id(2), 2, true)].into_iter(), &clock), after);
    }

    #[test]
    fn first_residency_departure_and_return_have_distinct_revisions() {
        let clock = Cell::new(0);
        let mut view = SourceRevision::new();
        let missing = view.observe(graph(), [(id(2), 0, false)].into_iter(), &clock);
        let landed = view.observe(graph(), [(id(2), 0, true)].into_iter(), &clock);
        let departed = view.observe(graph(), [(id(2), 0, false)].into_iter(), &clock);
        let returned = view.observe(graph(), [(id(2), 0, true)].into_iter(), &clock);
        assert!(missing < landed && landed < departed && departed < returned);
    }

    #[test]
    fn duplicate_order_and_graph_identity_are_observed_exactly() {
        let clock = Cell::new(0);
        let mut view = SourceRevision::new();
        let first = view.observe(graph(), [(id(2), 1, true), (id(2), 2, true)].into_iter(), &clock);
        let reordered = view.observe(graph(), [(id(2), 2, true), (id(2), 1, true)].into_iter(), &clock);
        let other_graph =
            view.observe((id(4), 0, true), [(id(2), 2, true), (id(2), 1, true)].into_iter(), &clock);
        assert!(first < reordered && reordered < other_graph);
    }

    #[test]
    fn replacement_owners_share_the_content_revision_clock() {
        let clock = Cell::new(0);
        let first = SourceRevision::new().observe(graph(), [(id(2), 0, true)].into_iter(), &clock);
        let second = SourceRevision::new().observe((id(3), 0, true), [(id(4), 0, true)].into_iter(), &clock);
        let replacement = SourceRevision::new().observe(graph(), [(id(2), 0, true)].into_iter(), &clock);
        assert!(first < second && second < replacement);
    }

    #[test]
    fn only_the_same_bounded_prefix_as_clip_table_is_observed() {
        let clock = Cell::new(0);
        let mut view = SourceRevision::new();
        let entries: Vec<_> = (0..=MAX_HELD_CLIPS).map(|index| (id(index as u8), 0, true)).collect();
        let first = view.observe(graph(), entries.iter().copied(), &clock);
        let mut beyond = entries.clone();
        beyond[MAX_HELD_CLIPS].1 = 1;
        assert_eq!(view.observe(graph(), beyond.iter().copied(), &clock), first);
        let shorter = view.observe(graph(), entries[..2].iter().copied(), &clock);
        assert!(shorter > first);
        assert!(view.clips[2..].iter().all(Option::is_none));
    }

    #[test]
    fn unchanged_source_comparisons_allocate_nothing() {
        let clock = Cell::new(0);
        let mut view = SourceRevision::new();
        let entries = [(id(2), 0, true), (id(3), 1, true)];
        let revision = view.observe(graph(), entries.into_iter(), &clock);
        assert!(sapphire_core::alloc::is_installed());
        let ((), counts) = sapphire_core::alloc::count_in_scope(|| {
            for _ in 0..1024 {
                assert_eq!(
                    view.observe(graph(), std::hint::black_box(entries).into_iter(), &clock),
                    revision
                );
            }
        });
        if sapphire_core::alloc::PER_THREAD_COUNTS {
            assert_eq!(counts.allocations, 0);
        }
    }

    #[test]
    fn revision_exhaustion_does_not_publish_an_alias() {
        let clock = Cell::new(u64::MAX);
        let mut view = SourceRevision::new();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            view.observe(graph(), [(id(2), 0, true)].into_iter(), &clock)
        }));
        assert!(result.is_err());
        assert_eq!((view.graph, view.len, view.revision), (None, 0, 0));
        assert_eq!(clock.get(), u64::MAX);
    }
}

/// A water body a zone draws (M6 W3b): its surface's mesh, and how it draws.
#[derive(Clone, Copy, Debug)]
pub(crate) struct DrawnWater {
    /// Its surface's ID (`.swater`).
    pub(crate) mesh: AssetId,
    pub(crate) look: BodyLook,
}

/// How a water body draws, as its zone names it: what [`WaterLook`] is once its material is uploaded.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct BodyLook {
    /// Position in the zone's presentation, starting at one to leave the sea plane first.
    order: u32,
    material: Option<AssetId>,
    probe: Option<u32>,
    shore_margin: f32,
    /// A river's falls, from its cooked reading (M6 H3b).
    falls: WaterFalls,
    /// Where a river's current comes to rest along it, `[from, to]` metres (M6 H3b, [`WaterLook::rest`]): before it
    /// enters the lake it ends in, or past a fall's foam at its mouth on into it, never over the foam; `[0, 0]` for a
    /// river that ends in no lake, for one with no room to rest past its foam, and for a lake.
    rest: [f32; 2],
    /// Its surface is frozen, as its volume in the zone's simulation is (M6 V6): it draws as ice.
    pub(crate) frozen: bool,
}

/// The water bodies `zone` draws from their cooked meshes, in its presentation's order: those with a surface mesh
/// but the sea, whose `.swater` is its coast's (M6 H2, [`ZoneSea::coast`]), each frozen as its volume in the zone's
/// simulation is (M6 V6).
pub(crate) fn drawn_water(zone: &ArchivedZone) -> Vec<DrawnWater> {
    let sea = zone_sea(zone).map(|sea| sea.body);
    zone.presentation
        .water
        .iter()
        .filter(|surface| Some(surface.id.to_native()) != sea)
        .enumerate()
        .filter_map(|(index, surface)| {
            let mesh = surface.mesh.as_ref().copied()?;
            let volume =
                zone.simulation.water.iter().find(|volume| volume.id.to_native() == surface.id.to_native());
            let frozen = volume.is_some_and(|volume| volume.surface == ZoneWaterSurface::Frozen);
            let river = surface.river.as_ref();
            let falls: Vec<WaterFall> = river.map_or_else(Vec::new, |river| {
                river
                    .falls
                    .iter()
                    .map(|fall| WaterFall {
                        along: fall.along.each_ref().map(|value| value.to_native()),
                        width: fall.width.each_ref().map(|value| value.to_native()),
                    })
                    .collect()
            });
            // Its current comes to rest where it ends in a lake, if it does (M6 H3b): before it enters the lake, or
            // past a fall's foam at its mouth on into it, by its speed where it enters.
            let mouth = river.and_then(|_| {
                sapphire_zone::water::river_mouth(&zone.simulation.water, surface.id.to_native())
            });
            let after = falls
                .iter()
                .map(|fall| sapphire_zone::water::river::foot_foam_end(fall.along[1], fall.width[1]))
                .reduce(f32::max);
            let speed = river.zip(mouth).map_or(0.0, |(river, [enters, _])| {
                let stretches = &river.stretches;
                let at = stretches
                    .iter()
                    .find(|stretch| enters <= stretch.along[1].to_native())
                    .or_else(|| stretches.last());
                at.map_or(0.0, |stretch| {
                    let [start, end] = stretch.along.each_ref().map(|value| value.to_native());
                    let [first, last] = stretch.speed.each_ref().map(|value| value.to_native());
                    let share = ((enters - start) / (end - start).max(1e-3)).clamp(0.0, 1.0);
                    first + (last - first) * share
                })
            });
            let rest = sapphire_zone::water::river::rest_reach(mouth, after, speed);
            let look = BodyLook {
                order: index as u32 + 1,
                material: surface.material.as_ref().copied(),
                probe: surface.probe.as_ref().map(|probe| probe.to_native()),
                shore_margin: surface.shore_margin.to_native(),
                falls: WaterFalls::new(&falls),
                rest,
                frozen,
            };
            Some(DrawnWater { mesh, look })
        })
        .collect()
}

/// A water body as the twin reads it (M6 H1a).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TwinWater {
    /// Its volume's shape.
    pub(crate) shape: WaterShape,
    /// The material its surface names.
    pub(crate) material: Option<AssetId>,
    /// Its `.swater`: the sea's coast (M6 H2).
    pub(crate) surface: Option<AssetId>,
    /// Its surface is frozen, as its volume is (M6 V6): the twin reads it as flat ice (after M6 Z3's review).
    pub(crate) frozen: bool,
}

/// The water bodies of `zone` the twin reads, in its presentation's order: each surface's volume's shape (the zone's
/// simulation keeps them by ID) and its material, whether it has a mesh or not.
pub(crate) fn twin_water(zone: &ArchivedZone) -> Vec<TwinWater> {
    let volumes = &zone.simulation.water;
    zone.presentation
        .water
        .iter()
        .filter_map(|surface| {
            let id = surface.id.to_native();
            let volume = volumes.iter().find(|volume| volume.id.to_native() == id)?;
            Some(TwinWater {
                shape: volume.to_native().shape,
                material: surface.material.as_ref().copied(),
                surface: surface.mesh.as_ref().copied(),
                frozen: volume.surface() == ZoneWaterSurface::Frozen,
            })
        })
        .collect()
}

/// How a zone's sea draws (M6 H1b, `--ocean`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeaDraw {
    /// Through the grid that follows the camera, as it ships.
    Grid,
    /// As one flat plane of two triangles out to the grid's horizon, through the cooked bodies' pipelines: what the
    /// grid's timed probe prices it against.
    Plane,
}

/// A zone's sea as the stage draws it (M6 H1b): its volume's ID and height, and its surface's material, probe and
/// margin, and its coast's `.swater` (M6 H2), none in a zone cooked before it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ZoneSea {
    pub body: u64,
    pub height: f32,
    pub material: Option<AssetId>,
    pub probe: Option<u32>,
    pub shore_margin: f32,
    pub coast: Option<AssetId>,
}

/// A sea's coast as the renderer takes it (M6 H2).
fn coast_info(map: &ShoreMap) -> WaterInfo<'_> {
    let (width, height) = map.size();
    WaterInfo {
        origin: map.origin(),
        texel: map.texel(),
        width,
        height,
        texels: map.texels(),
        flow_scale: 0.0,
    }
}

/// The sea of `zone`, if it has one: the first surface whose volume is an ocean (a zone holds one at most).
pub(crate) fn zone_sea(zone: &ArchivedZone) -> Option<ZoneSea> {
    let volumes = &zone.simulation.water;
    zone.presentation.water.iter().find_map(|surface| {
        let body = surface.id.to_native();
        let volume = volumes.iter().find(|volume| volume.id.to_native() == body)?;
        let ArchivedWaterShape::Ocean { height } = &volume.shape else { return None };
        Some(ZoneSea {
            body,
            height: height.to_native(),
            material: surface.material.as_ref().copied(),
            probe: surface.probe.as_ref().map(|probe| probe.to_native()),
            shore_margin: surface.shore_margin.to_native(),
            coast: surface.mesh.as_ref().copied(),
        })
    })
}

/// The sea's plane at `height` (`--ocean plane`): four corners out to the grid's horizon, their UV their X and Z,
/// two triangles counter-clockwise from above.
fn sea_plane(height: f32) -> ([[f32; 5]; 4], [u32; 6]) {
    let reach = sapphire_render::water::SEA_HORIZON;
    let corner = |x: f32, z: f32| [x * reach, height, z * reach, x * reach, z * reach];
    ([corner(-1.0, -1.0), corner(1.0, -1.0), corner(-1.0, 1.0), corner(1.0, 1.0)], [0, 2, 1, 1, 2, 3])
}

/// [`sea_plane`]'s surface, its info texture one texel of open sea over it.
fn plane_surface<'a>(height: f32, vertices: &'a [[f32; 5]], indices: &'a [u32]) -> WaterSurface<'a> {
    let reach = sapphire_render::water::SEA_HORIZON;
    WaterSurface {
        vertices,
        indices,
        bounds: (Vec3::new(-reach, height, -reach), Vec3::new(reach, height, reach)),
        info: WaterInfo {
            origin: [-reach, -reach],
            texel: 2.0 * reach,
            width: 1,
            height: 1,
            texels: std::slice::from_ref(&sapphire_render::water::OPEN_SEA),
            flow_scale: 0.0,
        },
    }
}

/// Whether a zone whose bodies are `water` and whose sea is `sea` draws through the water family's pipelines (for a
/// body that isn't frozen, or a sea drawn as a plane), through the ocean's grid and through the ice's (M6 V6): what a
/// zone's load and a layout of its pack build for it alike.
fn water_pipelines(water: &[DrawnWater], sea: Option<(ZoneSea, SeaDraw)>) -> (bool, bool, bool) {
    (
        water.iter().any(|body| !body.look.frozen) || matches!(sea, Some((_, SeaDraw::Plane))),
        matches!(sea, Some((_, SeaDraw::Grid))),
        water.iter().any(|body| body.look.frozen),
    )
}

/// Each body's look, by its surface's ID, as [`GpuAssets`] holds them for the zone on stage.
fn water_looks(water: &[DrawnWater]) -> HashMap<AssetId, BodyLook> {
    water.iter().map(|body| (body.mesh, body.look)).collect()
}

/// The foliage of a zone a trip is bringing, held in by its coming look: the foliage (M6 G2b), its kinds' meshes,
/// their impostor atlases (M6 W16) and its far trees (M6 W16c).
pub(crate) type ComingFoliage = (
    Option<Handle<Foliage>>,
    Vec<Handle<Mesh>>,
    Option<Vec<Handle<TextureAsset>>>,
    Option<Handle<ScatterSet>>,
);

/// The zone on stage, and what a recook of it names in place of what's on stage, on its way
/// ([`Content::follow_zone_names`]).
struct ZoneNames {
    zone: Handle<Zone>,
    /// Its pack, whose meshes' keys what it draws through starts from.
    pack: String,
    /// The version of it last read.
    seen: u32,
    /// [`AssetServer::pack_changes`] when it named something no pack held, so it's read again once a pack changes.
    absent: Option<u64>,
    probes: Option<Renamed<Handle<ProbeGrid>>>,
    sky: Option<Renamed<Handle<Material>>>,
    reflections: Option<Renamed<Handle<ReflectionProbes>>>,
    foliage: Option<Handle<Foliage>>,
    terrain: Option<Renamed<ZoneTerrain>>,
    /// What it draws through now, warming up for them off the frame.
    warmed: Option<WarmUpRequest>,
}

impl ZoneNames {
    /// `zone`, of pack `pack`, as it is now: what's on stage is what it names.
    fn read(zone: &Handle<Zone>, pack: &str, server: &AssetServer) -> Self {
        Self {
            zone: zone.clone(),
            pack: pack.to_owned(),
            seen: server.generation(zone),
            absent: None,
            probes: None,
            sky: None,
            reflections: None,
            foliage: None,
            terrain: None,
            warmed: None,
        }
    }
}

/// What a recooked zone names in place of what's on stage, or that it names none.
struct Renamed<T> {
    next: Option<T>,
    /// It failed to load, which is logged. It stays held, so the server loads it again from a later pack.
    failed: bool,
}

impl<T: Asset> Renamed<Handle<T>> {
    /// Asks for `wanted` in place of `held`: `None` if it's what's held, or in no pack (`absent` then says so).
    fn ask(
        server: &mut AssetServer,
        held: Option<&Handle<T>>,
        wanted: Option<AssetId>,
        absent: &mut bool,
    ) -> Option<Self> {
        if held.map(Handle::id) == wanted {
            return None;
        }
        let next = wanted.map(|id| asked(server, id, absent));
        if matches!(next, Some(None)) { None } else { Some(Self { next: next.flatten(), failed: false }) }
    }
}

impl<T> Renamed<T> {
    /// Takes `waiting`'s, once `state` says it's in: `Some(None)` where the zone names none now.
    fn take(waiting: &mut Option<Self>, what: &str, state: impl Fn(&T) -> LoadState) -> Option<Option<T>> {
        let renamed = waiting.as_mut()?;
        match renamed.next.as_ref().map_or(LoadState::Ready, state) {
            LoadState::Ready => waiting.take().map(|renamed| renamed.next),
            LoadState::Loading => {
                renamed.failed = false;
                None
            }
            LoadState::Failed(error) => {
                if !std::mem::replace(&mut renamed.failed, true) {
                    tracing::warn!(target: LOG_TARGET, %error, "a recooked zone keeps its last {what}");
                }
                None
            }
        }
    }
}

/// Asks for asset `id` a recooked zone names; one in no pack is warned of, and `absent` set.
fn asked<T: Asset>(server: &mut AssetServer, id: AssetId, absent: &mut bool) -> Option<Handle<T>> {
    let asked = server.load_with(id, LoadPriority::High);
    asked
        .inspect_err(|error| {
            tracing::warn!(target: LOG_TARGET, %error, "what a recooked zone names can't be asked for");
            *absent = true;
        })
        .ok()
}

/// Source generation read for the current zone or editor layout, and an in-flight replacement.
struct WaterSource {
    zone: Handle<Zone>,
    seen: Option<u32>,
    volumes: Vec<CookedWaterVolume>,
    pending: Option<WaterChange>,
    /// The asset no pack held when the replacement was asked for: it's asked for again once one does.
    absent: Option<AssetId>,
    blocked: bool,
    pinned: bool,
}

struct WaterChange {
    next: ComingWater,
    volumes: Vec<CookedWaterVolume>,
    inventory: PipelineInventory,
    request: Option<WarmUpRequest>,
    /// Part of it failed, which is logged. It stays held, so the server loads that part again from a later pack.
    failed: bool,
}

impl WaterSource {
    fn read(zone: &Handle<Zone>, server: &AssetServer) -> Self {
        Self {
            zone: zone.clone(),
            seen: Some(server.generation(zone)),
            volumes: Self::volumes(server.get(zone).expect("the installed zone is ready")),
            pending: None,
            absent: None,
            blocked: false,
            pinned: false,
        }
    }

    fn volumes(zone: &ArchivedZone) -> Vec<CookedWaterVolume> {
        zone.simulation.water.iter().map(|body| body.to_native()).collect()
    }
}

/// The water of a zone a trip is bringing (M6 W3b), asked for ahead of its arrival with the rest of its look:
/// its surfaces, uploaded unshown as they come, the materials they name, and how each draws, which
/// [`Content::arrive_in_zone`] hands to the stage in place of the last zone's.
#[derive(Default)]
pub(crate) struct ComingWater {
    meshes: Vec<Handle<WaterMesh>>,
    materials: Vec<Handle<Material>>,
    looks: HashMap<AssetId, BodyLook>,
    /// Its bodies as the twin reads them ([`twin_water`], M6 H1a).
    twin: Vec<TwinWater>,
    /// Its sea and how it draws (M6 H1b), put on the renderer at the arrival.
    sea: Option<(ZoneSea, SeaDraw)>,
}

impl ComingWater {
    /// Asks for `water`'s surfaces and materials at `priority`, and `sea`'s material (M6 H1b), with `twin`, its
    /// bodies as the twin reads them.
    pub(crate) fn ask(
        server: &mut AssetServer,
        (water, sea): (&[DrawnWater], Option<(ZoneSea, SeaDraw)>),
        twin: Vec<TwinWater>,
        priority: LoadPriority,
    ) -> Result<Self, String> {
        let materials = water
            .iter()
            .filter_map(|body| body.look.material)
            .chain(sea.and_then(|(sea, _)| sea.material))
            .map(|material| server.load_with(material, priority))
            .collect::<Result<_, _>>()
            .map_err(|error| error.to_string())?;
        // And the sea's coast (M6 H2), uploaded as it comes.
        let meshes = (water.iter().map(|body| body.mesh))
            .chain(sea.and_then(|(sea, _)| sea.coast))
            .map(|mesh| server.load_with(mesh, priority))
            .collect::<Result<_, _>>();
        Ok(Self {
            meshes: meshes.map_err(|error| error.to_string())?,
            materials,
            looks: water_looks(water),
            twin,
            sea,
        })
    }

    /// Whether all of it is in, or why it can't come.
    pub(crate) fn follow(&self, server: &AssetServer) -> Result<bool, String> {
        let states = self.meshes.iter().map(|mesh| ("surface", server.state(mesh)));
        let states = states.chain(self.materials.iter().map(|material| ("material", server.state(material))));
        let mut ready = true;
        for (what, state) in states {
            match state {
                LoadState::Failed(error) => return Err(format!("a water {what} didn't load: {error}")),
                LoadState::Loading => ready = false,
                LoadState::Ready => {}
            }
        }
        Ok(ready)
    }
}

#[cfg(test)]
mod laid_weather_tests {
    use std::sync::Arc;

    use sapphire_world::weather::{WeatherPlan, default_weather};

    use super::*;

    /// A laid weather's wet surfaces are the scene's (M6 Z1d): shares the tool sets decide them, so a dry share under
    /// a plan that rains lays none, and with no shares the plan's rain does.
    #[test]
    fn a_laid_weather_is_wet_as_the_scene_declares_it() {
        let shipped = default_weather();
        let rain = shipped.state("rain").expect("shipped");
        let raining = WeatherSystem::new(Arc::clone(&shipped), Some(WeatherPlan::always(rain)));
        assert!(LaidWeather::of(&raining, None).wet, "the plan's rain");
        assert!(!LaidWeather::of(&raining, Some(Weather::DRY)).wet, "dry shares over the plan's rain");
        let dry = WeatherSystem::new(shipped, None);
        let wet = Weather { wetness: 1.0, ..Weather::DRY };
        assert!(LaidWeather::of(&dry, Some(wet)).wet, "wet shares with no plan");
        assert!(!LaidWeather::of(&dry, None).wet, "nothing wets");
    }
}
