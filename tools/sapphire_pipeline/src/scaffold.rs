//! `new-character` (M6 C5): a model's sidecar, and every slot's anime character material and maps,
//! written with fresh IDs so the model cooks as a character with no hand edit.
//!
//! `sapphire_pipeline new-character --model <vrm|glb|fbx> [--out <dir>] [--role <role>]
//! [--preset <file>] [--part <slot>=<part>]…` does what a person did by hand before it, copying a
//! worked character's documents and making every ID afresh (docs/how-to-add.md's "A playable kind", step 1):
//!
//! 1. **The model** is copied into `--out` (the model's own folder when left out), unless it is there.
//! 2. **Its sidecar** starts from a preset ([`crate::preset`]): the document `--preset` names, or the
//!    built-in character preset of the model's kind. `--role` casts it, in place of the preset's role.
//! 3. **Every slot** is extracted as `extract-materials --all` extracts it ([`crate::extract`]): its
//!    material document under `<stem>/materials/`, with a VRM's or FBX's images as textures. Then, by
//!    the slot's part ([`Part`]), its document gains the maps the anime character shader reads, each a
//!    document with its sidecar under `<stem>/shading/`, named after the slot:
//!
//! | Document | Parts | What it starts as | Bound |
//! |---|---|---|---|
//! | `<slot>.ramp.ron` | all but eyes | A row per region holding its shade color end to end (its deep shade color below the deep threshold, where the material has one): the tint the band mode gave the shadow side | Always: `diffuse: Ramp` |
//! | `<slot>.ilm.ron` | all but eyes | The values the shader reads with no control map: highlights everywhere, no shadow bias, threshold ½, material ID 0 | Unless the material has a control map, or several regions (its vertices pick their regions, which a constant ID would override): written to paint, then bind |
//! | `<slot>.layers.ron` | skin and cloth | Every channel 1, what an unbound layer mask reads | Unless the material has one (a face's and hair's own masks take its place, so they have none) |
//! | `<slot>.facesdf.ron`, `<slot>_threshold_<angle>.png` | faces | Masks every 15° baked from the slot's own normals, as the figures' are (`figure::face`) | `surface: Face` |
//!
//! Skin of one region says it is skin to the weather (`wet_skin`, M6 Z3), which changes no dry frame.
//! Hair takes `surface: Hair` with its highlight at the defaults; eyes keep what the importer made of
//! them. A layer mask is a body's alone, so one the importer bound on a face or hair (a VRM's rim and
//! glow) is unbound, its document left under `maps/`. So the scaffolded character draws nearly as its
//! imported materials did, but for its face, shaded by its map, and those masks. Nearly: the ramp's
//! colors and the ILM's halves are stored in 8 bits (the shadow bias 128/255 is an offset of +0.004,
//! the threshold 0.502), and the band mode's softened deep step is a hard edge in the ramp. No test
//! compares the two looks. The maps are there to paint.
//!
//! Every texture and map sidecar it makes starts capped at the role's row (`max_size`, its `map`
//! side on each cook, and at most 1K on mobile), or with no role at 1K on mobile alone, so `check`'s
//! `map-size` and `uncapped-map` hold as made: a cap at or over a map's size changes nothing.
//!
//! # Parts
//!
//! A slot's part comes from `--part <slot>=<part>` if given, else from what the importer made of it
//! (VRoid Studio's eye materials are eyes, M1 C6), else from its name: VRoid Studio's
//! (`<Part>_<nn>_<GROUP>`: `HAIR` is hair, `SKIN` on the `Face` part the face, other `SKIN` and the
//! `FACE` group's mouth and lines skin, `EYE` eyes, `CLOTH` cloth), then whole words in any case, split
//! at anything but a letter and where a lower case letter meets a capital (`face`, `hair`, `eye` or
//! `eyes`, `skin` or `body`: `HairFront` is hair, `Hairpin` and `Surface` cloth), and cloth for anything
//! else.
//!
//! # Running it again
//!
//! It never overwrites a file. A second run over the same tree reads what is there and writes only
//! what is missing, so it changes nothing; a slot the sidecar binds is left alone, as extraction leaves
//! it. A file where the scaffold would write one of another kind (a texture's sidecar on a ramp's
//! path), another model under the model's name, a `--part` naming no slot, or a model copied into
//! another folder that names files beside it (a `.gltf`'s buffers, an FBX's images) is refused,
//! named, and nothing is written: the whole run is planned first (`extract::Plan`), every slot
//! through, before the first write.
//!
//! IDs come from one [`IdSource`]: the OS's randomness from the command, a seeded sequence in tests,
//! so a test's scaffold is the same bytes on every run.
//!
//! # Binding a painted ILM
//!
//! `new-character --model <model> [--out <dir>] --bind <slot>` ([`bind_ilm`], M6 C17), run once the slot's
//! material IDs are painted, binds the ILM the scaffold wrote and left unbound as the slot's `control_map`, its ID
//! from the ILM's sidecar, every other byte of the material as it was. It refuses an ILM whose material ID is
//! still a constant, a slot it wrote no ILM for or bound to another map, and a folder it didn't write; a slot
//! bound to its ILM already writes nothing ([`bind`]).
//!
//! # A variant
//!
//! `new-character --variant <base sidecar> --name <name>` ([`new_variant`], M6 C9) starts a costume or skin of a
//! scaffolded character: `<name>.variant.ron` beside the base, with a sidecar and a fresh ID, giving each slot the
//! base's sidecar binds the material it binds, so the document lists the slots to change and cooks as the base
//! looks. A merge group's members aren't listed ([`crate::variant::listed`]): where the group merges they're one
//! slot, which takes no other material but can be hidden, and a slot the document doesn't list draws the base's. Swap a slot's material for a skin, and hide slots and attach meshes for a costume
//! ([`crate::variant`]). It never overwrites either file: a second run keeps a document that is a variant of the
//! same base, and a file of anything else where one would go is an error naming it.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use glam::Vec3;
use sapphire_assets::material::{
    AnimeCharacterMaterial, CharacterSurface, DiffuseMode, FaceShading, HairShading, RampDiffuse,
};
use sapphire_assets::variant::{CharacterVariant, SlotMaterialDocument};

use crate::character_maps::MapKind;
use crate::character_maps::face_sdf::{Edges, FaceSdfMap, ThresholdMask};
use crate::character_maps::ilm::{ChannelInput, IlmMap, MaterialIdInput};
use crate::character_maps::layer_mask::{self, LayerMaskMap};
use crate::character_maps::ramp::{ColorStop, MaterialRamps, Ramp, RampMap, SrgbColor, StopRamp};
use crate::check::{self, Budget, Role};
use crate::cook::Cook;
use crate::extract::{self, ExtractError, ExtractOptions, Extraction, Finishing, Plan, Writer};
use crate::figure::face;
use crate::meta::{self, AssetMeta, IdSource, ImportSettings, MetaError};
use crate::preset::{self, ImportPreset, PresetError};
use crate::texture::MaxSize;

pub mod bind;

pub use bind::{BindError, BindIlm, BoundIlm, bind_ilm};

/// Texels a side of a face's threshold masks: the face SDF's size.
pub const MASK_SIZE: u32 = 512;

/// The size of the maps that start as constants: the smallest whole block.
const CONSTANT_SIZE: [u32; 2] = [4, 4];

/// What part of a character a slot is, which picks its maps (see the [module docs](self)).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Part {
    Skin,
    Face,
    Hair,
    Eye,
    /// Clothes, and anything no other part names.
    Cloth,
}

impl Part {
    pub const ALL: [Self; 5] = [Self::Skin, Self::Face, Self::Hair, Self::Eye, Self::Cloth];

    /// The part's name on the command line and in reports.
    pub fn name(self) -> &'static str {
        match self {
            Self::Skin => "skin",
            Self::Face => "face",
            Self::Hair => "hair",
            Self::Eye => "eye",
            Self::Cloth => "cloth",
        }
    }

    /// The part of the slot `name` whose importer made `generated` of it, when the command names none.
    pub fn of(name: &str, generated: &AnimeCharacterMaterial) -> Self {
        match generated.surface {
            CharacterSurface::Eye(_) => return Self::Eye,
            CharacterSurface::Face(_) => return Self::Face,
            CharacterSurface::Hair(_) => return Self::Hair,
            CharacterSurface::Body => {}
        }
        // VRoid Studio's names: a part, a number and its group in capitals, as `Face_00_SKIN`,
        // `HairBack_00_HAIR` or `N00_000_00_Body_00_SKIN (Instance)`.
        let tokens: Vec<&str> =
            name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
        let vroid = tokens.windows(3).find_map(|window| {
            let [part, number, group] = window else { return None };
            let numbered = number.chars().all(|c| c.is_ascii_digit());
            let grouped = ["HAIR", "SKIN", "FACE", "EYE", "CLOTH"].contains(group);
            (numbered && grouped).then_some((*part, *group))
        });
        match vroid {
            Some((_, "HAIR")) => return Self::Hair,
            Some(("Face", "SKIN")) => return Self::Face,
            // The `FACE` group is the mouth and the face's lines, drawn on the face's skin.
            Some((_, "SKIN" | "FACE")) => return Self::Skin,
            Some((_, "EYE")) => return Self::Eye,
            Some(_) => return Self::Cloth,
            None => {}
        }
        // Otherwise whole words in any case, split at anything but a letter and where a lower case
        // letter meets a capital: `hair_front` and `HairFront` are hair, `Hairpin` and `Surface` aren't.
        let words = words(name);
        let has = |names: &[&str]| words.iter().any(|word| names.contains(&word.as_str()));
        if has(&["face"]) {
            Self::Face
        } else if has(&["hair"]) {
            Self::Hair
        } else if has(&["eye", "eyes"]) {
            Self::Eye
        } else if has(&["skin", "body"]) {
            Self::Skin
        } else {
            Self::Cloth
        }
    }
}

/// `name`'s words in lower case, split at anything but a letter and where a lower case letter meets a
/// capital.
fn words(name: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    let mut last = None;
    for c in name.chars() {
        if !c.is_alphabetic() {
            last = None;
            continue;
        }
        let starts = match last {
            None => true,
            Some(previous) => char::is_lowercase(previous) && c.is_uppercase(),
        };
        if starts {
            words.push(String::new());
        }
        words.last_mut().expect("a word was started").extend(c.to_lowercase());
        last = Some(c);
    }
    words
}

impl fmt::Display for Part {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Returned for a part no [`Part`] is called.
#[derive(Debug, thiserror::Error)]
#[error("{0:?} isn't a part: skin, face, hair, eye or cloth")]
pub struct UnknownPart(String);

impl FromStr for Part {
    type Err = UnknownPart;

    fn from_str(name: &str) -> Result<Self, UnknownPart> {
        Self::ALL.into_iter().find(|part| part.name() == name).ok_or_else(|| UnknownPart(name.to_owned()))
    }
}

/// What [`new_character`] is asked to do.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NewCharacter {
    /// The model: a `.vrm`, `.glb`, `.gltf` or `.fbx`.
    pub model: PathBuf,
    /// The folder it goes in; the model's own when `None`.
    pub out: Option<PathBuf>,
    /// The role its new sidecar casts it in, in place of the preset's.
    pub role: Option<Role>,
    /// A preset document for its new sidecar, in place of the built-in one of its kind.
    pub preset: Option<PathBuf>,
    /// Use the model's authored levels on a new GLB, glTF or FBX sidecar.
    pub authored_lods: bool,
    /// Parts by slot name, in place of the ones the slots' names say.
    pub parts: BTreeMap<String, Part>,
}

/// What [`new_character`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scaffold {
    /// The model in its folder.
    pub model: PathBuf,
    /// Files written, in order: the model's copy, its sidecar, and every document, input and sidecar.
    pub written: Vec<PathBuf>,
    /// Each slot this run scaffolded, with its part.
    pub parts: Vec<(String, Part)>,
    /// Slots left alone, because the sidecar binds them already.
    pub kept: Vec<String>,
    /// Slots whose ILM document is written but not bound: their vertices pick their regions, so the
    /// map waits for its material IDs to be painted.
    pub unbound_ilm: Vec<String>,
    /// FBX maps left unbound because the image keeps a different texture class.
    pub conflicts: Vec<extract::RoleConflict>,
    /// The source names multiple levels but the sidecar imports them all as one mesh.
    pub unselected_levels: bool,
}

/// Errors from [`new_character`].
#[derive(Debug, thiserror::Error)]
pub enum ScaffoldError {
    #[error("{} isn't a model (.vrm, .glb, .gltf or .fbx)", .0.display())]
    NotAModel(PathBuf),
    #[error("--authored-lods requires a GLB, glTF or FBX mesh without clips or foliage")]
    UnsupportedLevels,
    #[error("{} already selects generated levels. Set `lods: (authored: true)` there before scaffolding", .0.display())]
    ExistingLevels(PathBuf),
    #[error(transparent)]
    Levels(#[from] crate::authored_levels::LevelError),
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
    #[error(
        "{} is another file than {}: move it, or scaffold into another folder",
        found.display(),
        model.display()
    )]
    ModelClash { model: PathBuf, found: PathBuf },
    #[error(
        "{} names files beside it that a copy into another folder would leave behind ({}): scaffold it in \
         its own folder (no --out), or move them with it",
        model.display(),
        files.join(", ")
    )]
    ExternalFiles { model: PathBuf, files: Vec<String> },
    #[error("--part names slot {slot:?}, but the model's slots are {}", slots.join(", "))]
    UnknownSlot { slot: String, slots: Vec<String> },
    #[error("{} is a {importer} source's sidecar: a variant's base is a character model's", sidecar.display())]
    NotABase { sidecar: PathBuf, importer: &'static str },
    #[error(
        "{0:?} isn't a variant's name: letters, digits, `_` and `-` only, the stem of `<name>.variant.ron`"
    )]
    VariantName(String),
    #[error("{} is there and isn't a variant of {base}: pick another --name", path.display())]
    VariantClash { path: PathBuf, base: sapphire_assets::AssetId },
    #[error("failed to write slot {slot:?}'s face masks")]
    Masks {
        slot: String,
        #[source]
        source: io::Error,
    },
    #[error(transparent)]
    Preset(#[from] PresetError),
    #[error(transparent)]
    Meta(#[from] MetaError),
    #[error(transparent)]
    Extract(#[from] ExtractError),
}

/// What [`new_variant`] is asked to do.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NewVariant {
    /// The base character's sidecar (`<model>.meta`), or its model.
    pub base: PathBuf,
    /// The variant's name: its document is `<name>.variant.ron`, beside the base.
    pub name: String,
}

/// What [`new_variant`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VariantScaffold {
    /// The variant's document.
    pub document: PathBuf,
    /// Files written, in order: the document and its sidecar, or neither when both were there.
    pub written: Vec<PathBuf>,
}

/// Starts the variant `request` asks for (see the [module docs](self#a-variant)), its ID from `ids`.
pub fn new_variant(request: &NewVariant, ids: &mut IdSource) -> Result<VariantScaffold, ScaffoldError> {
    let base_sidecar =
        if request.base.extension().is_some_and(|extension| extension == meta::SIDECAR_EXTENSION) {
            request.base.clone()
        } else {
            meta::sidecar_path(&request.base)
        };
    let base = meta::read(&base_sidecar)?;
    let Some(mesh) = base.importer.mesh() else {
        return Err(ScaffoldError::NotABase {
            sidecar: base_sidecar,
            importer: base.importer.importer_name(),
        });
    };
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    if request.name.is_empty() || !request.name.chars().all(plain) {
        return Err(ScaffoldError::VariantName(request.name.clone()));
    }
    let folder = base_sidecar.parent().unwrap_or(Path::new(""));
    let document_path = folder.join(format!("{}{}", request.name, crate::variant::SOURCE_SUFFIX));
    let sidecar = meta::sidecar_path(&document_path);
    let document = CharacterVariant {
        base: base.id,
        materials: crate::variant::listed(&mesh.materials, &mesh.merge)
            .into_iter()
            .map(|(slot, material)| SlotMaterialDocument { slot, material })
            .collect(),
        hidden: Vec::new(),
        attached: Vec::new(),
    };

    // Both files are checked before the first write: a document of another base, or a sidecar of another importer.
    let kept = document_path.exists();
    if kept {
        let bytes = fs::read(&document_path)
            .map_err(|source| ScaffoldError::Read { path: document_path.clone(), source })?;
        if !crate::variant::read(&bytes).is_ok_and(|found| found.base == base.id) {
            return Err(ScaffoldError::VariantClash { path: document_path, base: base.id });
        }
    }
    let settings = ImportSettings::for_source(&document_path).expect("a variant's path names its kind");
    if sidecar.exists() && !meta::read(&sidecar)?.importer.same_importer(&settings) {
        return Err(ScaffoldError::VariantClash { path: sidecar, base: base.id });
    }

    let mut scaffold = VariantScaffold { document: document_path.clone(), written: Vec::new() };
    if !kept {
        let text = sapphire_serialize::to_ron(&document).expect("a variant always serializes");
        let write_error = |source| ScaffoldError::Write { path: document_path.clone(), source };
        if meta::create_file(&document_path, text.as_bytes()).map_err(write_error)? {
            scaffold.written.push(document_path.clone());
        }
    }
    if !sidecar.exists() && meta::create(&sidecar, &AssetMeta::new(ids.next_id()?, settings))? {
        scaffold.written.push(sidecar);
    }
    Ok(scaffold)
}

/// Scaffolds the character `request` asks for (see the [module docs](self)), with new IDs from `ids`.
pub fn new_character(request: &NewCharacter, ids: &mut IdSource) -> Result<Scaffold, ScaffoldError> {
    let preset_name =
        preset::for_model(&request.model).ok_or_else(|| ScaffoldError::NotAModel(request.model.clone()))?;
    let read_error = |path: &Path| {
        let path = path.to_owned();
        move |source| ScaffoldError::Read { path, source }
    };
    let bytes = fs::read(&request.model).map_err(read_error(&request.model))?;
    let folder = match &request.out {
        Some(out) => out.clone(),
        None => request.model.parent().unwrap_or(Path::new("")).to_path_buf(),
    };
    let name = request.model.file_name().ok_or_else(|| ScaffoldError::NotAModel(request.model.clone()))?;
    let model = folder.join(name);
    let mut scaffold = Scaffold { model: model.clone(), ..Scaffold::default() };

    // The preset first, so a bad one writes nothing.
    let (name, preset) = match &request.preset {
        Some(path) => (path.display().to_string(), ImportPreset::read(path)?),
        None => (preset_name.to_owned(), ImportPreset::built_in(preset_name)?),
    };
    let write_error = |path: &Path| {
        let path = path.to_owned();
        move |source| ScaffoldError::Write { path, source }
    };

    // Everything is checked before the first write, so a refusal writes nothing: the model's place,
    // the files a model in another folder leaves behind, then the whole run as a plan, which meets
    // every slot name `--part` gives and every clash on the way.
    let copied = !model.exists();
    if !copied && fs::read(&model).map_err(read_error(&model))? != bytes {
        return Err(ScaffoldError::ModelClash { model: request.model.clone(), found: model });
    }
    if copied {
        let files = external_files(&request.model, &bytes);
        if !files.is_empty() {
            return Err(ScaffoldError::ExternalFiles { model: request.model.clone(), files });
        }
    }
    let sidecar = meta::sidecar_path(&model);
    let planned = if sidecar.exists() {
        meta::read(&sidecar)?
    } else {
        // Its ID is drawn when it is written, so the run's IDs come in the same order as ever.
        let mut meta = preset.sidecar(&name, &model, IdSource::seeded(0).next_id()?)?;
        if let Some(role) = request.role {
            meta.budget.get_or_insert_with(Budget::default).role = Some(role);
        }
        if request.authored_lods {
            let settings = meta.importer.mesh_mut().ok_or(ScaffoldError::UnsupportedLevels)?;
            settings.lods = crate::optimize::LodSettings::authored(settings.lods.mobile_skip());
        }
        meta
    };
    let authored = planned.importer.mesh().is_some_and(|mesh| mesh.lods.is_authored());
    if request.authored_lods && !authored {
        return Err(ScaffoldError::ExistingLevels(sidecar));
    }
    let levels = match &planned.importer {
        ImportSettings::Gltf(_) => crate::import::gltf::mesh_levels(&bytes)
            .map_err(|source| ExtractError::Gltf { path: model.clone(), source }),
        ImportSettings::Fbx(_) => crate::import::fbx::mesh_levels(&bytes)
            .map_err(|source| ExtractError::Fbx { path: model.clone(), source: Box::new(source) }),
        _ if authored => return Err(ScaffoldError::UnsupportedLevels),
        _ => Ok(Vec::new()),
    };
    if authored {
        if planned
            .importer
            .mesh()
            .is_some_and(|settings| settings.clips.is_some() || settings.foliage.is_some())
        {
            return Err(ScaffoldError::UnsupportedLevels);
        }
        crate::authored_levels::level_count(&levels?)?;
    } else {
        scaffold.unselected_levels = levels.is_ok_and(|levels| levels.len() > 1);
    }
    // Every texture and map starts capped at its role's row, so the maps meet `check` as made.
    let role = planned.budget.as_ref().and_then(|budget| budget.role);
    // A character's maps stay within `uncapped-map`'s 1K on mobile whatever its row says, and with no row.
    let max_size = match role {
        Some(role) => MaxSize {
            desktop: NonZeroU32::new(role.limits(Cook::Desktop).map),
            mobile: NonZeroU32::new(role.limits(Cook::Mobile).map.min(check::MOBILE_MAP)),
        },
        None => MaxSize { desktop: None, mobile: NonZeroU32::new(check::MOBILE_MAP) },
    };
    let options = ExtractOptions { all: true, max_size };
    let plan = Plan { sidecar: &planned, bytes: &bytes };
    slots(&model, &options, &mut IdSource::seeded(0), Some(plan), request)?;

    if copied {
        fs::create_dir_all(&folder).map_err(write_error(&folder))?;
        if meta::create_file(&model, &bytes).map_err(write_error(&model))? {
            scaffold.written.push(model.clone());
        }
    }
    if !sidecar.exists() {
        let meta = AssetMeta { id: ids.next_id()?, ..planned };
        if meta::create(&sidecar, &meta)? {
            scaffold.written.push(sidecar.clone());
        }
    }
    let (extraction, parts, unbound_ilm) = slots(&model, &options, ids, None, request)?;
    // Binding the materials edits the sidecar just written: one file, listed once.
    let listed = scaffold.written.len();
    for path in extraction.written {
        if !scaffold.written[..listed].contains(&path) {
            scaffold.written.push(path);
        }
    }
    scaffold.parts = parts;
    scaffold.kept = extraction.kept;
    scaffold.conflicts = extraction.conflicts;
    scaffold.unbound_ilm = unbound_ilm;
    Ok(scaffold)
}

/// Extracts and finishes every slot of `model` (or plans it, with `plan`): the extraction, each
/// slot's part, and the slots whose ILM is written unbound.
type Slots = (Extraction, Vec<(String, Part)>, Vec<String>);

fn slots(
    model: &Path,
    options: &ExtractOptions,
    ids: &mut IdSource,
    plan: Option<Plan<'_>>,
    request: &NewCharacter,
) -> Result<Slots, ScaffoldError> {
    let mut parts = Vec::new();
    let mut unbound_ilm = Vec::new();
    let known = |slots: &[&str]| match request.parts.keys().find(|slot| !slots.contains(&slot.as_str())) {
        Some(slot) => Err(ScaffoldError::UnknownSlot {
            slot: slot.clone(),
            slots: slots.iter().map(|slot| (*slot).to_owned()).collect(),
        }),
        None => Ok(()),
    };
    let extraction = extract::extract(model, options, ids, plan, known, |slot: Finishing<'_, '_>| {
        let part =
            request.parts.get(slot.slot).copied().unwrap_or_else(|| Part::of(slot.slot, slot.document));
        if !finish(slot.slot, part, slot.index, slot.stem, slot.root, slot.mesh, slot.document, slot.writer)?
        {
            unbound_ilm.push(slot.slot.to_owned());
        }
        parts.push((slot.slot.to_owned(), part));
        Ok::<_, ScaffoldError>(())
    })?;
    Ok((extraction, parts, unbound_ilm))
}

/// The files `model` names outside itself, which a copy into another folder would leave behind: a
/// glTF's (or GLB's) buffers and images by URI, and an FBX's images it doesn't embed.
fn external_files(model: &Path, bytes: &[u8]) -> Vec<String> {
    let extension = model.extension().map(|extension| extension.to_string_lossy().to_lowercase());
    match extension.as_deref() {
        Some("gltf" | "glb" | "vrm") => {
            // A GLB's JSON is its first chunk, after the 12-byte header and the chunk's 8.
            let json = match bytes.get(..4) {
                Some(b"glTF") => bytes
                    .get(12..16)
                    .map(|length| u32::from_le_bytes(length.try_into().expect("four bytes")) as usize)
                    .and_then(|length| bytes.get(20..20 + length))
                    .unwrap_or_default(),
                _ => bytes,
            };
            let Ok(document) = serde_json::from_slice::<serde_json::Value>(json) else { return Vec::new() };
            ["buffers", "images"]
                .into_iter()
                .filter_map(|key| document.get(key)?.as_array())
                .flatten()
                .filter_map(|entry| entry.get("uri")?.as_str())
                .filter(|uri| !uri.starts_with("data:"))
                .map(str::to_owned)
                .collect()
        }
        Some("fbx") => {
            let Ok(import) = crate::import::fbx::import_with_textures(bytes, crate::import::Levels::All)
            else {
                return Vec::new();
            };
            let mut files: Vec<String> = import
                .slots
                .iter()
                .flat_map(|slot| [&slot.base_color, &slot.normal])
                .flatten()
                .filter(|texture| texture.embedded.is_none() && !texture.file.is_empty())
                .map(|texture| texture.file.clone())
                .collect();
            files.sort();
            files.dedup();
            files
        }
        _ => Vec::new(),
    }
}

/// Writes slot `slot`'s maps as `part`'s, under `root`'s `shading/`, and binds them in its `document`:
/// see the [module docs](self). Whether its ILM document is bound (or it has none to bind).
#[expect(clippy::too_many_arguments, reason = "a slot's whole description, as extraction hands it over")]
fn finish(
    slot: &str,
    part: Part,
    index: usize,
    stem: &str,
    root: &Path,
    mesh: &crate::mesh::ImportedMesh,
    document: &mut AnimeCharacterMaterial,
    writer: &mut Writer<'_>,
) -> Result<bool, ScaffoldError> {
    if part == Part::Eye {
        return Ok(true);
    }
    let dir = root.join("shading");
    let path = |kind: MapKind| dir.join(format!("{stem}{}", kind.suffix()));
    let mut ilm_bound = true;

    if let DiffuseMode::Bands(bands) = &document.diffuse {
        let ramp = ramp(slot, document, bands.deep_threshold);
        let id = map(writer, &path(MapKind::Ramp), &ramp)?;
        document.diffuse = DiffuseMode::Ramp(RampDiffuse { map: id, mix: 1.0 });
    }
    if document.control_map.is_none() {
        let ilm = IlmMap {
            size: Some(CONSTANT_SIZE),
            specular_mask: ChannelInput::Constant(1.0),
            shadow_bias: ChannelInput::Constant(0.5),
            specular_threshold: ChannelInput::Constant(0.5),
            material_id: MaterialIdInput::Constant(0),
        };
        let id = map(writer, &path(MapKind::Ilm), &ilm)?;
        if document.regions.len() == 1 {
            document.control_map = Some(id);
        } else {
            ilm_bound = false;
        }
    }
    match part {
        Part::Face if !matches!(document.surface, CharacterSurface::Face(_)) => {
            let sdf = face_sdf(slot, index, stem, &dir, mesh, writer)?;
            let id = map(writer, &path(MapKind::FaceSdf), &sdf)?;
            document.surface = CharacterSurface::Face(FaceShading::new(id));
            // A layer mask is a body's: one the importer bound is left in `maps/`, unbound, as the
            // look-dev character's face has none.
            document.layer_mask = None;
        }
        Part::Hair if document.surface == CharacterSurface::Body => {
            document.surface = CharacterSurface::Hair(HairShading::default());
            document.layer_mask = None;
        }
        // Skin soaks in the rain as the face does (M6 Z3). With several regions, which are skin is the artist's.
        Part::Skin if document.regions.len() == 1 => document.regions[0].wet_skin = true,
        Part::Skin | Part::Face | Part::Hair | Part::Eye | Part::Cloth => {}
    }
    // A layer mask is a body's: a face's or hair's own masks take its place.
    if document.layer_mask.is_none() && document.surface == CharacterSurface::Body {
        let layers = LayerMaskMap {
            size: Some(CONSTANT_SIZE),
            matcap: layer_mask::unpainted(),
            metallic: layer_mask::unpainted(),
            emission: layer_mask::unpainted(),
            stocking: layer_mask::unpainted(),
        };
        document.layer_mask = Some(map(writer, &path(MapKind::LayerMask), &layers)?);
    }
    Ok(ilm_bound)
}

/// Writes the map document `map` at `path` unless a file is there, with its sidecar at the defaults a
/// cook would give it: its ID.
fn map<T: sapphire_reflect::Versioned + serde::Serialize + bevy_reflect::TypePath>(
    writer: &mut Writer<'_>,
    path: &Path,
    map: &T,
) -> Result<sapphire_assets::AssetId, ScaffoldError> {
    let text = sapphire_serialize::to_ron(map).expect("a map document always serializes");
    writer.file(path, || Ok(text.into_bytes()))?;
    let settings = ImportSettings::for_source(path).expect("a map document's path names its kind");
    Ok(writer.sidecar(path, settings)?)
}

/// A slot's ramp: a row per region of `document`, its shade color from end to end, or with a deep
/// threshold its deep shade color below it, as the band mode tinted the shadow side.
fn ramp(slot: &str, document: &AnimeCharacterMaterial, deep_threshold: Option<f32>) -> RampMap {
    let color = |rgb: [f32; 3]| {
        let [r, g, b] = rgb.map(|c| crate::color::unorm8(crate::color::linear_to_srgb(c)));
        SrgbColor([r, g, b, 255])
    };
    let stop = |at: f32, rgb: [f32; 3]| ColorStop { at, color: color(rgb), interpolation: None };
    // Where the band mode's deep threshold falls along the ramp, which runs from the split's input at
    // -1 (0) to the light split's threshold (1).
    let deep = deep_threshold
        .map(|deep| ((deep + 1.0) / (document.light_split.threshold + 1.0).max(1e-4)).clamp(0.0, 1.0));
    let materials = document
        .regions
        .iter()
        .enumerate()
        .map(|(i, region)| {
            let stops = match deep {
                Some(at) => vec![
                    stop(0.0, region.deep_shade_color),
                    stop(at, region.deep_shade_color),
                    stop(at, region.shade_color),
                    stop(1.0, region.shade_color),
                ],
                None => vec![stop(0.0, region.shade_color), stop(1.0, region.shade_color)],
            };
            let name = if document.regions.len() == 1 { slot.to_owned() } else { format!("{slot} {i}") };
            MaterialRamps { name, day: Ramp::Stops(StopRamp { interpolation: None, stops }), night: None }
        })
        .collect();
    RampMap { interpolation: Default::default(), materials }
}

/// Bakes slot `index`'s threshold masks from its normals into `dir` as `<stem>_threshold_<angle>.png`,
/// unless they are there, and gives the face SDF document that reads them.
fn face_sdf(
    slot: &str,
    index: usize,
    stem: &str,
    dir: &Path,
    mesh: &crate::mesh::ImportedMesh,
    writer: &mut Writer<'_>,
) -> Result<FaceSdfMap, ScaffoldError> {
    let names: Vec<(f32, String)> =
        face::ANGLES.iter().map(|&angle| (angle, format!("{stem}{}", face::mask_suffix(angle)))).collect();
    if writer.planning() {
        for (_, name) in &names {
            writer.file(&dir.join(name), || unreachable!("a plan writes nothing"))?;
        }
    } else if names.iter().any(|(_, name)| !dir.join(name).exists()) {
        let corners =
            mesh.lods[0].submeshes.iter().filter(|submesh| submesh.material as usize == index).flat_map(
                |submesh| {
                    let range =
                        submesh.first_index as usize..(submesh.first_index + submesh.index_count) as usize;
                    mesh.indices[range].as_chunks::<3>().0.iter().map(|triangle| {
                        triangle.map(|i| {
                            let vertex = &mesh.vertices[i as usize];
                            (vertex.uv, Vec3::from(vertex.normal))
                        })
                    })
                },
            );
        let masks = face::bake(corners, MASK_SIZE)
            .map_err(|source| ScaffoldError::Masks { slot: slot.to_owned(), source })?;
        for ((_, name), (_, png)) in names.iter().zip(masks) {
            writer.file(&dir.join(name), || Ok(png))?;
        }
    }
    let horizontal = names.into_iter().map(|(angle, path)| ThresholdMask { angle, path }).collect();
    // The bake's masks are black and white, so their edges read as binary ones.
    Ok(FaceSdfMap { horizontal, vertical: Vec::new(), allowed_violations: 0, edges: Edges::Binary })
}

#[cfg(test)]
mod tests;
