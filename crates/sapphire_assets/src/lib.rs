//! Runtime asset identity, formats and loading (spec §5.10).
//!
//! # Owns
//!
//! - Asset identity: [`AssetId`], the GUID cooked data refers to assets by (rule R5), re-exported
//!   from `sapphire_serialize`, beneath this crate because the plain-data formats it reads name
//!   assets too.
//! - Cooked formats shared by the cooker (`sapphire_pipeline`, which writes them) and the
//!   runtime (which reads them): [`mesh`], `.smesh` meshes with quantized vertex streams,
//!   LODs, skins, morph targets and material slots, read in place (M1 A5); [`texture`], KTX2
//!   files whose levels the renderer uploads as they are (M1 A2), cut into a tail and
//!   [`texture_level`]s (`.smip`) since M5 M3; and [`material`], `.smat`
//!   materials holding their family's GPU parameter block and texture references (M1 A3). The
//!   mesh element encodings and the material blocks live here too, both directions, so cooker
//!   and runtime can't drift apart.
//! - The material documents: one RON document type per material family (anime character,
//!   environment, foliage, sky, fog card), and packing them into GPU blocks, which runtime
//!   tools (live link, the overlay) can do as well as the cooker.
//! - What the anime character maps' texels mean ([`character_maps`], M1 A7): the ILM channel
//!   assignment and material-ID and shadow-bias encodings, the ramp rows, and the SDF
//!   face-map angle encoding, for the same reason; and since M1 C3 the light in head space the
//!   face map is compared with, and the face mask and expression map's channels.
//! - Character rigs ([`rig`], `.srig`, M1 A6): a character's humanoid bone map, expressions
//!   as morph-target weights, look-at, spring bones and constraints, cooked from VRM files
//!   for animation (M2) to read.
//! - Character motions ([`motion`], `.smotion`, M5 C4): a playable kind's own spring tuning, IK weights and
//!   which of its spring chains it wears as cloth, cooked from `sapphire_anim`'s motion document.
//! - Skeletons and animation clips ([`skeleton`], `.sskel`, and [`clip`], `.sclip`, M2 N1): a
//!   character's joints as an asset that meshes and clips name, and motion as sparse tracks of
//!   quantized keys, read in place. Together with rigs and graph programs these formats come
//!   from `sapphire_pose_formats`, so `sapphire_body_pose` can sample them without the asset server.
//!   [`AssetKind::references`] checks their bytes and dependencies here.
//! - Scripts (`.sscript`, M3 L2): `sapphire_bytecode`'s `ScriptChunk`, loaded like any kind and read by
//!   whoever runs it, with no VM here.
//! - Dialogues (`.sdialogue`, M3 Q2): `sapphire_dialogue`'s `Dialogue`, loaded like any kind and walked by
//!   a game.
//! - Ambient probe grids ([`probes`], `.sprobe`, M1 W5): a zone's baked sky visibility and bounce
//!   light per time-of-day key, in a sparse grid of bricks, which the renderer relights.
//! - Reflection probes ([`reflections`], `.sreflect`, M5 L2): a zone's local cubes per time-of-day key,
//!   the scene without the sky and how much of the sky each direction sees, which the renderer blends,
//!   adds the live sky to and prefilters.
//! - Where collider sets go (`.scol`, M2 D3): [`AssetKind::Colliders`] packs and loads them. Their
//!   format and checks are `sapphire_colliders`', which has no reason to know about packs.
//! - Where zones go (`.szone`, M3 W1): [`AssetKind::Zone`] packs and loads them and says what they
//!   reach ([`AssetKind::reach`]). Their format and checks are `sapphire_zone`'s.
//! - Fonts and font chains (M3 U3, spec §5.17): [`font`], fonts cut down for a pack with what their
//!   cook read, and which fonts answer for each use of type and script. Plain data as well, so the
//!   cooker writes them without linking a shaper (`sapphire_text`, which shapes with the bytes).
//! - What a mesh's material slots draw through, as data: [`PipelineKey`], which packs list per mesh
//!   (M3 K1) and the renderer derives its pipelines from, so the cooker needn't link the renderer.
//! - Where timelines go (`.stimeline`, M3 Q1): [`AssetKind::Timeline`] packs and loads them. Their format
//!   and checks are `sapphire_timeline`'s.
//! - Sounds and cues (M2 E1, spec §5.15): [`sound`], `.ssound` Ogg Vorbis files with what their cook
//!   learned, and the decoder cook and runtime share; [`cue`], the RON documents (cooked to `.scue`)
//!   that say how sounds play. Both are plain data, so the cooker reads and writes them without
//!   linking a mixer (`sapphire_audio`, which plays them). Music and voice (M3 A1) likewise: [`score`],
//!   stems by a fight's phase (`.sscore`), and [`voice`], one language's lines by key (`.svoice`). A voice
//!   sound's [`mouth`] curve (M5 C6) is cooked into its `.ssound`, for a face to say it with, its visemes from a
//!   line's [`phonemes`] sidecar where it has one (M6 U14).
//! - The cue table ([`cue_table`], M2 E3, moved here in M6 T19): what each of the simulation's cues fires, by
//!   name, as the document `sapphire_cues` resolves and fires and the editor opens. No cook reads it; it's here
//!   so the editor reflects it without linking the renderer.
//! - Effects libraries ([`effects`], `.seffects`, M6 N1): `sapphire_vfx`'s library, kept as the document that
//!   crate reads, so its schema has one home; here only its envelope and type are checked. Painted sheets
//!   ([`effect_sheet`], `.ssheet`, M6 N4a): a flipbook's frames as layers of 256², laid out as a library's
//!   effects atlas reads them.
//! - Where foliage goes (`.sfoliage` and `.sscatter`, M6 G1a): [`AssetKind::Foliage`] and [`AssetKind::Scatter`]
//!   pack and load a foliage document's kinds and a zone's per-cell scatter sets. Their format, checks and
//!   placement are `sapphire_zone::foliage`'s. A lake's or a river's drawn surface (`.swater`, M6 W3a):
//!   [`AssetKind::WaterMesh`], its mesh and info texture, a zone's sub-asset (`sapphire_zone::water`).
//! - Terrain (`.sterrain` and `.sterrainlayers`, M6 W12a): [`AssetKind::TerrainTile`] packs and loads a zone's
//!   cooked tile a cell, a sub-asset of the zone, and [`AssetKind::TerrainLayers`] a terrain's layer table.
//!   Their format and checks are `sapphire_zone::terrain`'s; the simulation's heights ride inline in the zone.
//! - Shelter (`.sshelter`, M6 W6): [`AssetKind::Shelter`] packs and loads a zone's cooked shelter tile a cell, a
//!   sub-asset of the zone that streams with its cell. Its format and checks are `sapphire_zone::shelter`'s.
//! - Ragdoll profiles ([`ragdoll`], `.sragdoll`, M6 A13): a skeleton's bodies, masses and joint limits, generated
//!   at cook from its source's humanoid map and loaded beside the skeleton; and the override document
//!   (`<name>.ragdoll.ron`) the cook reads for the rest.
//! - Body profiles (`.sphysique`, M7 I2): [`AssetKind::Physique`] packs and loads a character mesh's segments,
//!   capsules, skin anchors, soft regions and joint limits, fitted at cook and found by the mesh it belongs to.
//!   Their format and checks are `sapphire_body`'s. [`physique`] has their file names and the document
//!   (`<name>.body.ron`) that corrects one. Nothing reads them yet.
//! - Costume and skin variants ([`variant`], `.svariant`, M6 C9): a character's other looks over one base mesh,
//!   its slots by index drawn with other materials or hidden, and static meshes at its joints.
//! - Animation graphs (M2 N3, spec §5.13): [`graph`], the RON documents (cooked to `.sgraph`) that say
//!   how a character's clips play: which layers, which states, what plays for which move. Plain
//!   data, with its clips as dependencies. `sapphire_body_pose` runs it.
//! - Where string tables go (`.sloc`, M3 V2): [`AssetKind::Strings`] packs and loads them. Their format
//!   is `sapphire_strings`', and running them `sapphire_loc`'s, which has no reason to know about packs.
//! - Packs ([`pack`], M1 A4): the `.spack` files content ships in, cooked assets by ID in
//!   independently compressed 64 KB blocks (zstd or lz4) under blake3 hashes, with the reader,
//!   its integrity checks and the writer the packer uses. Each asset's [`AssetKind`] says how it
//!   is checked ([`AssetKind::references`]) and budgeted.
//! - Loading ([`AssetServer`], M1 A4): mounting packs, whose tables of contents are the runtime's
//!   only index from ID to data (rule R5); typed handles, strong ([`Handle`]) and weak
//!   ([`WeakHandle`]); the load pipeline (IO reads by priority, decode jobs on the job system's
//!   workers, dependencies first, a GPU upload queue under a per-frame budget); and residency
//!   (per-kind budgets, LRU eviction of unused assets, pinning). [`AssetServer`]'s docs describe
//!   each stage.
//! - The release manifest ([`manifest`], `release.smanifest`, M4 P1): one signed file naming every pack of a
//!   release by its size and header hash and every other shipped file by its blake3, and the shipping mount
//!   that refuses a pack it doesn't name ([`AssetServer::mount_only_released`]). Signing is the pipeline's;
//!   this crate only verifies.
//! - Hot reload's runtime half (M1 A8): [`AssetServer::remount`] reads a changed pack again and
//!   reloads what its hashes say changed, through the same pipeline, swapping each new version in
//!   behind the asset's handles once it is uploaded. Every version an app is sent carries a
//!   [generation](Upload::generation), so it replaces its copy in place; materials are sent again
//!   when a texture they bind is replaced; [`AssetServer::generation`] and
//!   [`AssetServer::take_changes`] tell CPU systems what changed. A new version that fails keeps
//!   the old one. The triggers are elsewhere: the desktop's file watching
//!   (`sapphire_hot_reload`, dev builds) and live link (`sapphire_livelink`, M1 A9), which serves
//!   pushed packs through a [`PackSource`] of its own and remounts them.
//!
//! # Does not own
//!
//! - Creating IDs, `.meta` sidecars, import settings, the content cache and deciding what goes
//!   in which pack with which codec: the pipeline (tools). The runtime never generates an ID,
//!   so it never needs entropy.
//! - Importing, optimizing and simplifying meshes: the pipeline. [`mesh::Mesh::from_vertices`]
//!   packs procedural single-LOD meshes and nothing more.
//! - Data formats in general (RON documents, the rkyv cooked envelope): `sapphire_serialize`.
//! - Files and the IO thread: `sapphire_platform` (spec §4.3), reached through a
//!   [`PackSource`] the app provides, so this crate and the tools that use it never link SDL
//!   (ADR 0001). Threads for decoding: `sapphire_jobs`.
//! - Uploading: the app's uploader gets each asset as plain cooked data ([`Upload`]) and calls
//!   the renderer, which never sees handles or the server (rule R4).
//! - Watching files, or any other reason to remount: the app decides when a pack changed.
//! - Skinning and morphing: the renderer (M1 R2) and animation (`sapphire_anim`, M2), which
//!   also samples clips, simulates spring bones and evaluates constraints and expressions from a
//!   rig.
//! - Checking that a material's textures exist and suit their slots: the pipeline, which knows
//!   texture classes. Binding textures and drawing materials: the renderer.
//!
//! # Later milestones
//!
//! - Group packs for characters (zones' came with M3 W1, and an encounter ships in its zone's): an asset is in one mounted
//!   pack only, so it moves between packs by a
//!   remount of the pack it left and then of the pack it moved to, in that order. (Live link
//!   needed no overlay mounts to push only what changed: its source serves the new pack whole,
//!   assembled on the device from the changed assets it received and the rest of the pack it had.)
//! - Letting packs a signed release manifest names skip bytecheck (spec §5.9).
//! - Cancelling the reads of assets dropped before they load; pinning by group (party, encounter)
//!   rather than by handle. Packs stay read, not memory-mapped (spec §5.1, "File system").

pub mod character_maps;
pub mod cue;
pub mod cue_table;
pub mod documents;
pub mod effect_sheet;
pub mod effects;
pub mod font;
mod kind;
pub mod manifest;
pub mod material;
pub mod mesh;
pub mod mix;
pub mod motion;
pub mod mouth;
pub mod pack;
pub mod phonemes;
pub mod physique;
mod pipeline_key;
pub mod probes;
pub mod ragdoll;
pub mod ramp;
pub mod reflections;
pub mod score;
mod server;
pub mod sound;
pub mod texture;
pub mod texture_level;
pub mod ui;
pub mod variant;
pub mod voice;

pub use kind::{AssetError, AssetKind};
pub use pipeline_key::{PipelineKey, SlotMaterial};
pub use sapphire_pose_formats::{clip, graph, rig, skeleton};
pub use sapphire_serialize::{AssetId, ParseAssetIdError};
pub use server::{
    Asset, AssetBudgets, AssetChange, AssetServer, AssetSlot, AssetStats, CpuResident, Handle, LoadError,
    LoadPriority, LoadState, MemoryPackSource, MountError, MountState, NamedAsset, PackFile, PackSource,
    ReadDone, RemountReport, TextureAsset, Unloaded, UnmountReport, UntypedHandle, Upload, UploadError,
    UploadReport, WeakHandle,
};
