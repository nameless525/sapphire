//! `new-character --bind <slot>` (M6 C17): binds the ILM document `new-character` wrote and left unbound, once
//! its material IDs are painted, so no ID is copied by hand.
//!
//! The scaffold writes the ILM of a slot whose vertices pick its regions but leaves the slot's material without a
//! `control_map`, since the ILM's constant material ID would override the vertices' ([module docs](super)). Once
//! a person has painted the IDs (`material_id: Image(path: …)`), this sets the material's `control_map` to the
//! ILM's ID, the one in its sidecar, and its `control_fold` to false, through the document model's edits
//! ([`Document::set`]): every other byte of the material stays as it was, comments and order included, and each
//! edit lands only if the result reads back as the material with that field alone changed. The fold is turned off
//! because a map with only its IDs painted holds one value a region in R, G and B, which the cook would otherwise
//! fold into the regions and unbind (`crate::material::fold`), taking each pixel's region from the vertices again:
//! the bind would change nothing.
//!
//! Before it writes, it generates the map as the cook does ([`character_maps::generate`], with the ILM sidecar's
//! settings), so a painted image the cook would refuse is refused here in the cook's words, and a map whose IDs
//! pick one region of the material everywhere (a bake that gave the slot one ID) is refused as unpainted. So is
//! an ID past the material's regions, which the shader would clamp: in a merged body (M6 K4) that reads another
//! member's region.
//!
//! It finds both documents where the scaffold put them: the model's sidecar binds the slot to a material document
//! under `<stem>/materials/`, and the slot's ILM is `<stem>/shading/<the material's stem>.ilm.ron`, with an ILM
//! sidecar. It refuses, naming the slot and writing nothing, a slot with no ILM there (an eye, or a material that
//! came with a control map of its own), a material bound to another control map, an ILM whose material ID is
//! still a constant or picks one region, an ILM the cook would refuse, and a model whose folder the scaffold
//! didn't write. A material that binds its ILM already, unfolded (or folded, where its ILM's IDs are a constant
//! or the material has one region, as a one-region slot's the scaffold bound), is left alone, and said so, so a
//! second run writes nothing.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sapphire_assets::AssetId;
use sapphire_assets::character_maps::ilm::{MATERIAL_ID, decode_material_id};
use sapphire_assets::material::AnimeCharacterMaterial;
use sapphire_document::{Document, PropertyPath, Refused, Step, kinds, registry_of};

use crate::character_maps::ilm::{IlmMap, MaterialIdInput};
use crate::character_maps::{self, MapError, MapKind};
use crate::meta::{self, ImportSettings, MetaError};
use crate::sources::Sources;

/// What [`bind_ilm`] is asked to do: the model and folder as `new-character` was given them, and the slot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BindIlm {
    /// The character's model.
    pub model: PathBuf,
    /// The folder it was scaffolded into; the model's own when `None`.
    pub out: Option<PathBuf>,
    /// The slot whose ILM to bind.
    pub slot: String,
}

/// What [`bind_ilm`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoundIlm {
    /// The slot's material document.
    pub material: PathBuf,
    /// Its ILM document.
    pub ilm: PathBuf,
    /// The ILM's ID, now the material's `control_map`.
    pub id: AssetId,
    /// Whether the material was written: `false` when it bound the ILM already.
    pub written: bool,
}

/// Why [`bind_ilm`] wrote nothing.
#[derive(Debug, thiserror::Error)]
pub enum BindError {
    #[error("can't bind slot {slot:?}: {} isn't a character `new-character` scaffolded: {why}", model.display())]
    NotScaffolded { slot: String, model: PathBuf, why: String },
    #[error("--bind names slot {slot:?}, but {}'s sidecar binds {}", model.display(), slots.join(", "))]
    UnknownSlot { model: PathBuf, slot: String, slots: Vec<String> },
    #[error(
        "slot {slot:?} has no ILM to bind: `new-character` wrote none at {} (it writes none for an eye, or for a \
         material that came with a control map of its own)",
        ilm.display()
    )]
    NoIlm { slot: String, ilm: PathBuf },
    #[error(
        "slot {slot:?} is bound to another control map already ({bound} in {}): set its `control_map` to None first \
         to bind its ILM, {ilm}",
        material.display()
    )]
    BoundElsewhere { slot: String, material: PathBuf, bound: AssetId, ilm: AssetId },
    #[error(
        "slot {slot:?}'s ILM {} still gives every texel material ID {id}: paint its IDs first (`material_id: \
         Image(path: \"<file>.png\")`), since bound as it is it would override the regions its vertices pick",
        ilm.display()
    )]
    Unpainted { slot: String, ilm: PathBuf, id: u8 },
    #[error(
        "slot {slot:?}'s ILM {} picks region {region} of its material's {regions} everywhere: paint each region's \
         ID (a bake gives a material slot one), since bound as it is it would override the regions its vertices pick",
        ilm.display()
    )]
    OneRegion { slot: String, ilm: PathBuf, region: u8, regions: usize },
    #[error(
        "slot {slot:?}'s ILM {} paints material ID {id}, past its material's {regions} regions (IDs 0 to {}): \
         paint only the material's own regions, since the shader would read another region for it",
        ilm.display(), regions - 1
    )]
    PastRegions { slot: String, ilm: PathBuf, id: u8, regions: usize },
    #[error(
        "slot {slot:?}'s ILM {}: its input {} is {}x{}, but the document's `size` says {}x{}: take the `size` line \
         out, which only constants need",
        ilm.display(), input.display(), found[0], found[1], size[0], size[1]
    )]
    SizeLeftIn { slot: String, ilm: PathBuf, input: PathBuf, found: [u32; 2], size: [u32; 2] },
    #[error("slot {slot:?}'s ILM {} doesn't cook", ilm.display())]
    Map {
        slot: String,
        ilm: PathBuf,
        #[source]
        source: Box<MapError>,
    },
    #[error("{} doesn't read: {why}", path.display())]
    Unreadable { path: PathBuf, why: String },
    #[error("failed to read {}", path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("can't bind the ILM in {}", path.display())]
    Edit {
        path: PathBuf,
        #[source]
        source: Refused,
    },
    #[error("failed to write {}", path.display())]
    Write {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error(transparent)]
    Meta(#[from] MetaError),
}

/// Binds the ILM `new-character` wrote for `request`'s slot as its material's control map (see the
/// [module docs](self)).
pub fn bind_ilm(request: &BindIlm) -> Result<BoundIlm, BindError> {
    let folder = match &request.out {
        Some(out) => out.clone(),
        None => request.model.parent().unwrap_or(Path::new("")).to_path_buf(),
    };
    let not_scaffolded = |why: String| BindError::NotScaffolded {
        slot: request.slot.clone(),
        model: request.model.clone(),
        why,
    };
    let (Some(name), Some(stem)) = (request.model.file_name(), request.model.file_stem()) else {
        return Err(not_scaffolded("it names no file".to_owned()));
    };
    let model = folder.join(name);
    let root = folder.join(stem);
    let sidecar = meta::sidecar_path(&model);
    if !sidecar.is_file() {
        return Err(not_scaffolded(format!("{} isn't there", sidecar.display())));
    }
    let character = meta::read(&sidecar)?;
    let Some(mesh) = character.importer.mesh() else {
        let importer = character.importer.importer_name();
        return Err(not_scaffolded(format!("{} is a {importer} source's sidecar", sidecar.display())));
    };
    let Some(&material_id) = mesh.materials.get(&request.slot) else {
        return Err(BindError::UnknownSlot {
            model: model.clone(),
            slot: request.slot.clone(),
            slots: mesh.materials.keys().cloned().collect(),
        });
    };

    let materials = root.join("materials");
    let material =
        document_with_id(&materials, crate::material::SOURCE_SUFFIX, material_id)?.ok_or_else(|| {
            not_scaffolded(format!(
                "its sidecar binds slot {:?} to {material_id}, which no document under {} is",
                request.slot,
                materials.display()
            ))
        })?;
    let material_stem =
        file_name(&material).strip_suffix(crate::material::SOURCE_SUFFIX).expect("found by it");
    let ilm = root.join("shading").join(format!("{material_stem}{}", MapKind::Ilm.suffix()));
    if !ilm.is_file() {
        return Err(BindError::NoIlm { slot: request.slot.clone(), ilm });
    }
    let ilm_sidecar = meta::sidecar_path(&ilm);
    if !ilm_sidecar.is_file() {
        return Err(not_scaffolded(format!("{} has no sidecar", ilm.display())));
    }
    let ilm_meta = meta::read(&ilm_sidecar)?;
    let settings = match &ilm_meta.importer {
        ImportSettings::CharacterMap(settings, _) if settings.kind() == MapKind::Ilm => settings,
        importer => {
            let importer = importer.importer_name();
            return Err(not_scaffolded(format!(
                "{} is a {importer} source's sidecar",
                ilm_sidecar.display()
            )));
        }
    };
    let id = ilm_meta.id;

    let text = read_text(&material)?;
    let registry = Arc::new(registry_of::<AnimeCharacterMaterial>());
    let mut document = Document::open(text, kinds::material(), registry);
    let Some((control_map, control_fold, regions)) =
        document.value().map(|value| (value.control_map, value.control_fold, value.regions.len()))
    else {
        let why = document.failure().map_or_else(String::new, |failure| failure.message().to_owned());
        return Err(BindError::Unreadable { path: material, why });
    };
    let slot = || request.slot.clone();
    if let Some(found) = control_map.filter(|&found| found != id) {
        return Err(BindError::BoundElsewhere { slot: slot(), material, bound: found, ilm: id });
    }
    let ilm_text = read_text(&ilm)?;
    let painted: IlmMap = sapphire_serialize::from_ron(&ilm_text)
        .map_err(|error| BindError::Unreadable { path: ilm.clone(), why: error.to_string() })?;
    let bound = BoundIlm { material: material.clone(), ilm: ilm.clone(), id, written: false };
    if let MaterialIdInput::Constant(constant) = painted.material_id {
        // A one-region slot's constant ILM, which the scaffold bound and the cook folds, is as it should be.
        if control_map == Some(id) {
            return Ok(bound);
        }
        return Err(BindError::Unpainted { slot: slot(), ilm, id: constant });
    }
    if control_map == Some(id) && !control_fold {
        return Ok(bound);
    }

    // The map as the cook generates it: what it refuses, and whether its IDs pick more than one region.
    let map = character_maps::generate(&ilm, ilm_text.as_bytes(), settings, &Sources::default()).map_err(
        |error| match error {
            MapError::InputSize { path, found, expected } if painted.size == Some(expected) => {
                BindError::SizeLeftIn { slot: slot(), ilm: ilm.clone(), input: path, found, size: expected }
            }
            error => BindError::Map { slot: slot(), ilm: ilm.clone(), source: Box::new(error) },
        },
    )?;
    // The regions its IDs pick. An ID past the material's regions is refused rather than clamped as the shader
    // clamps it: in a merged body (M6 K4) the shader's regions run on into the other members', so such an ID
    // would draw another member's region.
    let picked: BTreeSet<u8> =
        map.image.pixels.iter().map(|pixel| decode_material_id(pixel[MATERIAL_ID]).get()).collect();
    if let Some(&id) = picked.last().filter(|&&id| usize::from(id) >= regions.max(1)) {
        return Err(BindError::PastRegions { slot: slot(), ilm, id, regions: regions.max(1) });
    }
    if let [region] = picked.into_iter().collect::<Vec<_>>()[..] {
        // A material of one region, its ILM bound already (the scaffold binds one): it has no other region to
        // paint, and the fold keeps its one ID as the vertices'.
        if control_map == Some(id) && regions <= 1 {
            return Ok(bound);
        }
        return Err(BindError::OneRegion { slot: slot(), ilm, region, regions });
    }

    let field = |name: &str| PropertyPath::root().join(Step::Field(name.to_owned()));
    let edit_error = |source| BindError::Edit { path: material.clone(), source };
    document.set("bind the slot's ILM", &field("control_map"), &Some(id)).map_err(edit_error)?;
    document.set("keep the painted IDs", &field("control_fold"), &false).map_err(edit_error)?;
    meta::replace_file(&material, document.text().as_bytes())
        .map_err(|source| BindError::Write { path: material.clone(), source })?;
    Ok(BoundIlm { written: true, ..bound })
}

/// The document under `dir` whose name ends with `suffix` and whose sidecar holds `id`, if there is one.
fn document_with_id(dir: &Path, suffix: &str, id: AssetId) -> Result<Option<PathBuf>, BindError> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(source) => return Err(BindError::Read { path: dir.to_owned(), source }),
    };
    let mut documents = Vec::new();
    for entry in entries {
        let path = entry.map_err(|source| BindError::Read { path: dir.to_owned(), source })?.path();
        if file_name(&path).ends_with(suffix) && path.is_file() {
            documents.push(path);
        }
    }
    documents.sort();
    for path in documents {
        let sidecar = meta::sidecar_path(&path);
        if sidecar.is_file() && meta::read(&sidecar)?.id == id {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

fn file_name(path: &Path) -> &str {
    path.file_name().and_then(|name| name.to_str()).unwrap_or_default()
}

fn read_text(path: &Path) -> Result<String, BindError> {
    fs::read_to_string(path).map_err(|source| BindError::Read { path: path.to_owned(), source })
}
