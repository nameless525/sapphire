//! The benchmark's ground cover (M6 G6b): the species in `bench/cover/`, each built at its variants by
//! [`crate::tree::cover`], for the nature zone's foliage to place (M6 G2b) beside the trees.
//!
//! `cover.ron` (`sapphire::pipeline::BenchCover`) lists the species, each a spec in `species/`, and each
//! preset's atlas size. Every species writes its own folder, the same at every preset but its atlas's size
//! and on every cook:
//!
//! | File (in `<species>/`) | What |
//! |---|---|
//! | `<species>_<variant>.glb` | A variant's model, cast as ground cover (`budget: (role: Cover)`) so `sapphire_pipeline check` holds it to the cover row; its sidecar binds its materials and, for a plant, bakes its foliage |
//! | `leaves.png`, `stone.png` | A plant's painted atlas, capped to the cover row's 512 a side on desktop and 256 on the phones where it's over them, or a rock's swatches; a grass clump has none |
//! | `<slot>.material.ron` | The materials its slots draw with: foliage for a plant, the environment family for a rock |
//!
//! The stones' variants each have their own swatches and material, `stone_<variant>.png` and
//! `rock_<variant>.material.ron` (M6 W22b, `OWN_SWATCHES`).
//!
//! A model is found by its path's ID, [`super::asset_id`]`("cover", "<species>/<species>_<variant>.glb")`, as
//! any part names another's assets.

use std::collections::BTreeMap;
use std::path::Path;

use bevy_reflect::TypePath;
use sapphire_assets::AssetId;
use sapphire_assets::material::MaterialDocument;
use sapphire_reflect::Versioned;
use serde::{Deserialize, Serialize};

use super::{BenchError, Preset, Presets, Source, asset_id, document_bytes, read_document};
use crate::check::{Budget, Role, Rule, Waiver};
use crate::cook::Cook;
use crate::material::MaterialSettings;
use crate::meta::{ImportSettings, MeshSettings};
use crate::optimize::LodSettings;
use crate::texture::{ColorSettings, TextureClass, TextureSettings};
use crate::tree::cover::{self, CoverMaterial, CoverSpecies};

/// This part's folder, under `bench/` and in the output.
pub const PART: &str = "cover";

/// The ground cover's document, `bench/cover/cover.ron` (`sapphire::pipeline::BenchCover`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TypePath)]
#[type_path = "sapphire::pipeline"]
#[serde(deny_unknown_fields)]
pub struct BenchCover {
    /// Each species' spec, `species/<name>.cover.ron`, by name.
    pub species: Vec<String>,
    pub presets: Presets<CoverScale>,
}

impl Versioned for BenchCover {
    const VERSION: u32 = 1;
}

/// What a preset makes of the ground cover.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoverScale {
    /// The plants' atlases' side: a power of two from 64 to 1024.
    pub atlas: u32,
}

/// A species' folder's path to its file `name`.
fn path(species: &CoverSpecies, name: &str) -> String {
    format!("{}/{name}", species.name)
}

/// A variant's model's path.
pub fn model_path(species: &CoverSpecies, variant: usize) -> String {
    path(species, &format!("{}_{}.glb", species.name, species.variants[variant].name))
}

/// Every species `dir` (`bench/cover/`) lists, read and checked, in its order.
pub fn species(dir: &Path) -> Result<Vec<CoverSpecies>, BenchError> {
    let document = dir.join("cover.ron");
    let cover: BenchCover = read_document(&document)?;
    let mut species: Vec<CoverSpecies> = Vec::new();
    for name in &cover.species {
        let read = cover::read(&dir.join("species").join(format!("{name}{}", cover::SPEC_EXTENSION)))?;
        if read.name != *name || species.iter().any(|other| other.name == read.name) {
            return Err(BenchError::Invalid {
                path: document.clone(),
                why: format!("species {name:?} is listed twice, or its spec names another"),
            });
        }
        species.push(read);
    }
    Ok(species)
}

/// Generates the ground cover from the documents in `dir` (`bench/cover/`) at `preset`'s atlas size: the same
/// for every cook.
pub fn generate(dir: &Path, preset: Preset, _cook: Cook) -> Result<Vec<Source>, BenchError> {
    let document = dir.join("cover.ron");
    let cover: BenchCover = read_document(&document)?;
    let atlas = cover.presets.get(preset).atlas;
    if !atlas.is_power_of_two() || !(64..=1024).contains(&atlas) {
        return Err(BenchError::Invalid {
            path: document,
            why: format!("{preset}'s atlas is {atlas}: a power of two from 64 to 1024"),
        });
    }
    let mut sources = Vec::new();
    for species in species(dir)? {
        species_sources(&species, atlas, &mut sources)?;
    }
    Ok(sources)
}

/// `species`' sources, a plant's atlas `atlas` a side; each of a species `OWN_SWATCHES` names draws with its
/// own swatches and material.
pub fn species_sources(
    species: &CoverSpecies,
    atlas: u32,
    sources: &mut Vec<Source>,
) -> Result<(), BenchError> {
    let id_of = |path: &str| asset_id(PART, path);
    if !OWN_SWATCHES.contains(&species.name.as_str()) {
        return species_sources_as(species, atlas, &id_of, sources);
    }
    let painted = species.atlas(atlas)?;
    let first = sources.len();
    for variant in 0..species.variants.len() {
        // `stone.png` and `rock.material.ron` as `stone_<variant>.png` and `rock_<variant>.material.ron`.
        let own = |name: &str| {
            let (stem, extension) = name.split_once('.').expect("a cover file names its extension");
            path(species, &format!("{stem}_{}.{extension}", species.variants[variant].name))
        };
        let atlas_id = painted.as_ref().map(|painted| id_of(&own(painted.name)));
        let materials = species.materials(atlas_id);
        let ids = materials.iter().map(|(slot, name, _)| ((*slot).to_owned(), id_of(&own(name)))).collect();
        let painted = painted.as_ref().map(|painted| (own(painted.name), painted));
        let named = materials.into_iter().map(|(_, name, material)| (own(name), material));
        variant_sources(species, variant, ids, painted, named.collect(), sources)?;
    }
    // Each swatch past the first in path order is a copy of it, which the check asks a reason for.
    let mut swatches: Vec<usize> =
        (first..sources.len()).filter(|&at| sources[at].path.ends_with(".png")).collect();
    swatches.sort_by(|&a, &b| sources[a].path.cmp(&sources[b].path));
    for at in swatches.into_iter().skip(1) {
        let waiver = Waiver {
            rule: Rule::DuplicateTexture,
            cook: None,
            why: "each stone variant has its own swatches, so one no zone places leaves its material and \
                  swatches out of the zones' packs alone (M6 W22b)"
                .to_owned(),
        };
        sources[at] = sources[at].clone().with_budget(Budget { role: None, waive: vec![waiver] });
    }
    Ok(())
}

/// The species whose variants each draw with swatches and a material of their own (M6 W22b): the stones, whose
/// small variant no zone places. A variant no zone places is in the benchmark's shared pack, and so is all it
/// reaches, and that pack never runs beside the content (`cargo xtask golden`'s and the counts' with-content folder
/// links the benchmark's zone packs alone, and refuses a cook whose shared pack holds what a zone pack's asset
/// uses): a material those variants shared with the ones placed would go with them, and the placed ones would
/// never load.
const OWN_SWATCHES: [&str; 1] = ["rock"];

/// [`species_sources`], each found by the ID `id_of` gives its path: the benchmark's, or a game's own plant's
/// ([`crate::plant`], M6 G8).
pub(crate) fn species_sources_as(
    species: &CoverSpecies,
    atlas: u32,
    id_of: &dyn Fn(&str) -> AssetId,
    sources: &mut Vec<Source>,
) -> Result<(), BenchError> {
    let id = |name: &str| id_of(&path(species, name));
    let painted = species.atlas(atlas)?;
    let atlas_id = painted.as_ref().map(|painted| id(painted.name));
    let materials = species.materials(atlas_id);
    let ids: BTreeMap<String, AssetId> =
        materials.iter().map(|(slot, name, _)| ((*slot).to_owned(), id(name))).collect();
    for variant in 0..species.variants.len() {
        variant_sources(species, variant, ids.clone(), None, Vec::new(), sources)?;
    }
    let painted = painted.as_ref().map(|painted| (path(species, painted.name), painted));
    let named = materials.into_iter().map(|(_, name, material)| (path(species, name), material)).collect();
    // The atlas and the materials once, after every model.
    variant_files(painted, named, sources)
}

/// A variant's model, its slots drawing with `materials`, and after it `painted` and `named` ([`variant_files`]).
fn variant_sources(
    species: &CoverSpecies,
    variant: usize,
    materials: BTreeMap<String, AssetId>,
    painted: Option<(String, &cover::Atlas)>,
    named: Vec<(String, CoverMaterial)>,
    sources: &mut Vec<Source>,
) -> Result<(), BenchError> {
    let mesh = MeshSettings {
        lods: LodSettings::none(),
        materials,
        foliage: species.foliage(variant),
        ..MeshSettings::default()
    };
    let model = super::trees::plant_model(
        model_path(species, variant),
        species.model_glb(variant)?,
        mesh,
        "increase form.strands or form.cards, or reduce form.clumps or form.card",
    )?;
    sources.push(model.with_budget(Budget { role: Some(Role::Cover), waive: Vec::new() }));
    variant_files(painted, named, sources)
}

/// An atlas at its path, capped to the cover row's side on every cook (`Role::Cover`'s map cap, 512 on desktop and
/// 256 on the phones), and each material at its path.
fn variant_files(
    painted: Option<(String, &cover::Atlas)>,
    named: Vec<(String, CoverMaterial)>,
    sources: &mut Vec<Source>,
) -> Result<(), BenchError> {
    if let Some((at, painted)) = painted {
        // Painted as asked, and stored on each cook at most at the cover row's side.
        sources.push(Source::asset(
            at,
            painted.png.clone(),
            ImportSettings::Texture(TextureSettings {
                class: TextureClass::Color(ColorSettings::default()),
                max_size: Role::Cover.map_cap(painted.side),
            }),
        ));
    }
    for (at, material) in named {
        let invalid = |error: sapphire_assets::material::MaterialError| BenchError::Invalid {
            path: at.clone().into(),
            why: format!("{error:#}"),
        };
        let bytes = match &material {
            CoverMaterial::Foliage(material) => {
                material.validate().map_err(invalid)?;
                document_bytes(material)
            }
            CoverMaterial::Environment(material) => {
                material.validate().map_err(invalid)?;
                document_bytes(material)
            }
        };
        sources.push(Source::asset(at, bytes, ImportSettings::Material(MaterialSettings::default())));
    }
    Ok(())
}
