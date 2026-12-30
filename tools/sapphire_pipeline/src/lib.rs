//! Asset pipeline: sidecars, importers, bakers, cookers and the content cache. Never shipped.
//!
//! Turns authored source assets (under `content/`) into the cooked files the runtime loads
//! (spec §5.27). The runtime never links this crate (rule R1): it only reads cooked bytes,
//! and xtask runs the pipeline as a process.
//!
//! # Owns
//!
//! - [`font_subset`]: a font cut down to a string table's characters, its variable axes kept.
//! - [`meta`]: `.meta` sidecars, which give every source asset its [`AssetId`], import
//!   settings, and the only place new IDs are made.
//! - [`import`]: source file → engine-neutral intermediate: an
//!   [`ImportedMesh`](mesh::ImportedMesh) with skins, morph targets, authored outline normals
//!   and anime character materials generated from the source's, or a
//!   [`SourceImage`](import::image::SourceImage) from PNG, TGA or EXR. glTF and FBX
//!   ([`import::fbx`], M1 A10, through `ufbx`) import to the same intermediate, so everything
//!   downstream is shared. VRM 1.0 and 0.x files ([`import::vrm`], M1 A6) import as a mesh
//!   whose MToon materials map onto anime character materials, and a
//!   [`CharacterRig`](sapphire_assets::rig::CharacterRig): humanoid, expressions, look-at,
//!   spring bones and constraints.
//! - [`plant`]: the `gen-plant` command (M6 G8), a tree's or a cover's sources written into a content tree from its
//!   species' spec.
//! - [`sidecar_edit`]: the `set-foliage` command (M6 G9), one field of a sidecar changed where it stands,
//!   every other byte kept: what the Blender add-on's foliage panel writes through.
//! - [`extract`]: the `extract-materials` command, which writes a mesh's materials out as
//!   material documents bound in its sidecar, a VRM's images as texture sources, and an FBX's
//!   textures bound where they lie or, embedded, written out.
//! - [`zone`]: zone documents (`.zone.ron`): prefabs placed and merged into a mesh per cell, and the
//!   `.szone` that names them (M3 W1)
//! - [`assembly`]: assembly documents (`.assembly.ron`), kit pieces placed into one static mesh
//!   and re-materialed in slots of the project's own, cooked as meshes (M1 X1's town).
//! - [`mesh`]: the mesh intermediate, and packing it into the cooked
//!   [`Mesh`](sapphire_assets::mesh::Mesh) (quantized streams).
//! - [`skeleton`]: a character's skeleton cut to a cook's cap (M6 C8): its deepest spring-chain joints
//!   dropped from the skeleton, the mesh and the rig, their weights folded into the joints above.
//! - [`bake`]: derived data computed offline: smoothed outline normals where none are authored.
//! - [`optimize`]: meshoptimizer's vertex-cache, overdraw and vertex-fetch orders, and the LOD
//!   chain each cook keeps.
//! - [`authored_levels`]: a mesh's levels as modelled in its source (`_LOD<n>` nodes, FBX level groups), held
//!   to LOD0 and cooked in place of the simplifier's where the sidecar asks (M6 C14).
//! - [`texture`]: texture classes and their per-cook formats, mip chains, and compression
//!   through ctt into KTX2 [`Texture`](sapphire_assets::texture::Texture)s.
//! - [`character_maps`]: the anime character maps, generated from RON documents and cooked
//!   as textures: SDF face maps from threshold masks, ramps from color stops, and ILM maps and
//!   layer masks (M1 C7) packed from separate masks or color textures' channels.
//! - [`procedural`]: procedural textures (`.ptex.ron`, M5 B1), a tiling surface of blocks or stones
//!   described in a few lines, rasterized at cook as its colour, normal or mask map.
//! - [`material`]: material documents (`.material.ron`) cooked to
//!   [`Material`](sapphire_assets::material::Material)s, checked against the textures (and
//!   character maps) they reference, whose swizzles they record.
//! - [`probes`]: ambient probe grid documents (`.probes.ron`) baked to
//!   [`ProbeGrid`](sapphire_assets::probes::ProbeGrid)s (M1 W5): sky visibility and bounce light
//!   per time-of-day key, ray traced on the CPU over the meshes they name.
//! - [`reflections`]: a zone's reflection probes baked on the same tracer to
//!   [`ReflectionProbes`](sapphire_assets::reflections::ReflectionProbes) (`.sreflect`, M5 L2): a cube
//!   per probe and time-of-day key, the scene without the sky and the sky's share in alpha.
//! - [`encounter`]: encounter documents (`.encounter.ron`) cooked to `.sencounter`, a zone's fights (M3 B2).
//! - [`enemy`]: enemy documents (`.enemy.ron`) cooked to `.senemy`, one kind of enemy (M3 B3).
//! - [`playable`]: playable kinds (`.playable.ron`) cooked to `.splayable`, what draws one (M5 C8).
//! - [`motion`]: character motions (`.motion.ron`) cooked to `.smotion`, a kind's own springs' tuning, IK
//!   weights and cloth (M5 C4).
//! - [`colliders`]: collider documents (`.colliders.ron`) cooked to
//!   [`ColliderSet`](sapphire_colliders::ColliderSet)s (M2 D3): a zone's static collision.
//! - [`timeline`]: timeline documents (`.timeline.ron`) cooked to
//!   [`Timeline`](sapphire_timeline::Timeline)s (M3 Q1): a cutscene or a cinematic.
//! - [`cook`]: import, bake, optimize or compress, and validate for a target cook, written to
//!   disk through the content cache; a source can cook to sub-assets beside its own (a VRM's
//!   rig).
//! - [`pack`]: the last stage (M1 A4): a cook's outputs into packs, the files content ships in,
//!   with the grouping rules and the codec each kind is compressed with.
//! - [`audit`]: the report every cook writes beside its cooked files (M6 K1): maps' bytes by class, the alpha
//!   census, which control-map channels are constant per region, the simplifier's locks and their cost.
//! - [`check`]: `sapphire_pipeline check` (M6 C1): each character against its role's row of spec §3.4, and the
//!   content rules, with the waivers sidecars give, for the content tests, CI and an artist's tools alike.
//! - [`index`]: the asset index every cook writes beside its cooked files (M6 C2), `index.json`: each asset's
//!   kind, source, pack, bytes, dependencies both ways, texture thumbnail, mesh levels, the audit's records
//!   and the check's results; what `sapphire_pipeline graph` walks.
//! - [`timing`]: how long a cook took (M6 C12), each phase's and each asset's time, read through
//!   `sapphire_time` into the cook report only, never into anything a cook writes; what `cook --report` prints.
//! - [`release`]: the release manifest a cook writes beside its packs, and signing a release and laying it
//!   out for a static host (M4 P1). The only code that signs one: no build of the game links it.
//! - [`cache`]: the cache key over everything that determines a cooked output or a pack, and the
//!   local store of cooked outputs and pack encodings by key.
//! - [`lookdev`]: the look-dev scene's generated sources (M1 X1): the town's painted maps and
//!   the character's hair mask.
//! - [`combat`]: the combat slice's generated sources (M2 O4): the enemy's model, palette and
//!   masks.
//! - [`figure`]: figures built from specs (M3 C2): an enemy's skinned model and the maps its
//!   material reads, from `tools/figures/`.
//! - [`tree`]: trees grown from species specs (M6 G6a): a model an age by space colonization, a leaf
//!   atlas painted in brush strokes and the foliage materials, for the benchmark's `trees` part.
//! - [`bench`](mod@bench): the benchmark's content (M5 B1), a source tree generated from `bench/`'s documents at a
//!   preset's scale for a cook under `target/`, never committed and never shipped.
//! - [`samples`]: procedurally generated source assets used to bring up the renderer: the
//!   mannequin, the shader swatches' maps and materials, the face test head with its face
//!   maps and material, the sky's maps and material, the environment's courtyard with its
//!   environment materials and maps, and the hard-edged outline sample (M1 C4).
//!
//! # Does not own
//!
//! - The [`AssetId`] type, the cooked formats (`.smesh`, the KTX2 texture profile, `.smat`,
//!   `.srig`, what the character maps' texels mean, `.spack` packs) and the material documents
//!   and their GPU blocks: `sapphire_assets`, shared with the runtime.
//! - Simulating spring bones and evaluating constraints and expressions: animation
//!   (`sapphire_anim`, M2), from the rigs cooked here.
//! - Baking masks from a character in Blender: a script under `tools/blender/`, described
//!   in `docs/blender-mask-bake.md`.
//! - Document and archive formats: `sapphire_serialize` (sidecars are its RON documents).
//! - Locking and output locations: xtask (`cargo xtask content` cooks into
//!   `target/content/<cook>/` with the cache in `target/content/cache/`).
//!
//! # Cooked files and IDs
//!
//! Loose cooked files mirror their source paths (`samples/mannequin.glb` →
//! `samples/mannequin.smesh`): what tools read, and what hot reload (A8) will watch. The runtime
//! never sees them. Content ships as packs ([`pack`], M1 A4), whose tables of contents map each
//! [`AssetId`] to its data, so the runtime addresses assets by ID alone (rule R5). The packer
//! gets each asset's ID and output from the cook in process ([`cook::CookReport`]), so no
//! ID-to-path manifest exists anywhere. Sub-assets (a VRM's rig beside its mesh, `alicia.srig`)
//! are assets like any other there and in packs, with IDs derived from their source's
//! ([`meta::sub_asset_id`]).
//!
//! # Later milestones
//!
//! - FBX and VRMA clips, retargeting by humanoid map, and baked per-tick tables: N1's second part
//!   (M2).
//! - FBX and glTF: a second UV set's cooked stream, once a material reads one (M6 C13 reads FBX's
//!   anime data by set name and ignores further sets, as glTF's `TEXCOORD_1` is).
//! - VRM: as the anime character family gains what MToon still has and it lacks (a rim mask, a
//!   shade map, UV animation, a cull mode, a GI flattening per material), the MToon mapping
//!   fills it, and extraction binds the textures it already writes.
//!   `VRMC_springBone_extended_collider` and VRMA animations (`VRMC_vrm_animation`) with M2's
//!   animation.
//! - Pack groups per zone, character and encounter once those exist as documents (see
//!   [`pack`]), a shared cache, and the editor's daemon mode.
//!
//! [`AssetId`]: sapphire_assets::AssetId

// The crate's clippy.toml bans `std`'s transcendentals, so what it cooks and generates is the same
// bytes on every OS (spec §5.27, "Reproducible cooks"). Unit tests build their inputs and measure
// results with them freely: nothing they compute is written, and clippy still holds the crate's own
// code to the bans in its non-test build.
#![cfg_attr(test, allow(clippy::disallowed_methods, reason = "tests' own arithmetic is never cooked"))]

pub mod ambience;
pub mod anim_graph;
pub mod assembly;
pub mod audio;
pub mod audit;
pub mod authored_levels;
pub mod bake;
pub mod bench;
pub mod cache;
pub mod character_maps;
pub mod check;
pub mod clip;
pub mod code_names;
pub mod colliders;
mod color;
pub mod combat;
pub mod content_check;
pub mod cook;
pub mod cook_lock;
pub mod dialogue;
pub mod documents;
pub mod effect_sheet;
pub mod effects;
pub mod encounter;
pub mod enemy;
pub mod extract;
pub mod figure;
pub mod foliage;
pub mod font;
pub mod font_field;
pub mod font_subset;
pub mod generators;
mod gltf_writer;
pub mod icon;
pub mod import;
pub mod index;
pub mod keypose;
pub mod loc;
pub mod lookdev;
pub mod material;
pub mod merge;
pub mod mesh;
pub mod meta;
pub mod motion;
pub mod moves;
pub mod nav;
pub mod optimize;
pub mod pack;
mod parallel;
pub mod physique;
pub mod plant;
pub mod playable;
pub mod preset;
pub mod probes;
pub mod procedural;
pub mod ragdoll;
pub mod reflections;
pub mod refusal;
pub mod release;
pub mod samples;
pub mod scaffold;
pub mod script;
pub mod sidecar_edit;
pub mod skeleton;
pub mod sources;
pub mod terrain;
#[cfg(test)]
mod test_util;
mod text_tokens;
pub mod texture;
pub mod timeline;
pub mod timing;
pub mod tree;
pub mod ui;
pub mod variant;
pub mod vo;
pub mod zone;
