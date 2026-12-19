//! The benchmark's trees (M6 G6a): the species in `bench/trees/`, grown at each of their ages by
//! [`crate::tree`], for the nature zone's forest to place (M6 G2b).
//!
//! `trees.ron` (`sapphire::pipeline::BenchTrees`) lists the species, each a spec in `species/`, and each
//! preset's atlas size. Every species writes its own folder, the same at every preset but its atlas's size
//! and on every cook:
//!
//! | File (in `<species>/`) | What |
//! |---|---|
//! | `<species>_<age>.glb` | An age's model ([`crate::tree::mesh`]), cast as a tree (`budget: (role: Tree)`) so `sapphire_pipeline check` holds it to the tree row; its sidecar binds the two materials and bakes its leaves' normals from its clumps |
//! | `leaves.png` | The leaf atlas ([`crate::tree::atlas`]), capped to the tree row's 1024 a side on desktop and 512 on the phones where it's over them |
//! | `bark.material.ron`, `leaves.material.ron` | The foliage materials every age draws with |
//!
//! A tree is found by its path's ID, [`super::asset_id`]`("trees", "<species>/<species>_<age>.glb")`, as
//! any part names another's assets.

use std::path::Path;

use bevy_reflect::TypePath;
use sapphire_assets::AssetId;
use sapphire_assets::material::MaterialDocument;
use sapphire_reflect::Versioned;
use serde::{Deserialize, Serialize};

use super::{BenchError, Preset, Presets, Source, asset_id, document_bytes, read_document};
use crate::bake::foliage::{self, FoliageError};
use crate::check::{Budget, Role};
use crate::cook::Cook;
use crate::material::MaterialSettings;
use crate::meta::{ImportSettings, MeshSettings};
use crate::optimize::LodSettings;
use crate::texture::{ColorSettings, TextureClass, TextureSettings};
use crate::tree::{self, BARK_SLOT, LEAVES_SLOT, TreeSpecies};

/// This part's folder, under `bench/` and in the output.
pub const PART: &str = "trees";

/// The trees' document, `bench/trees/trees.ron` (`sapphire::pipeline::BenchTrees`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TypePath)]
#[type_path = "sapphire::pipeline"]
#[serde(deny_unknown_fields)]
pub struct BenchTrees {
    /// Each species' spec, `species/<name>.tree.ron`, by name.
    pub species: Vec<String>,
    pub presets: Presets<TreeScale>,
}

impl Versioned for BenchTrees {
    const VERSION: u32 = 1;
}

/// What a preset makes of the trees.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TreeScale {
    /// The leaf atlases' side: a power of two from 64 to 2048.
    pub atlas: u32,
}

/// A species' folder's path to its file `name`.
fn path(species: &TreeSpecies, name: &str) -> String {
    format!("{}/{name}", species.name)
}

/// An age's model's path.
pub fn model_path(species: &TreeSpecies, age: usize) -> String {
    path(species, &format!("{}_{}.glb", species.name, species.ages[age].name))
}

/// Every species `dir` (`bench/trees/`) lists, read and checked, in its order.
pub fn species(dir: &Path) -> Result<Vec<TreeSpecies>, BenchError> {
    let document = dir.join("trees.ron");
    let trees: BenchTrees = read_document(&document)?;
    let mut species: Vec<TreeSpecies> = Vec::new();
    for name in &trees.species {
        let read = tree::read(&dir.join("species").join(format!("{name}{}", tree::SPEC_EXTENSION)))?;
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

/// Generates the trees from the documents in `dir` (`bench/trees/`) at `preset`'s atlas size: the same for
/// every cook.
pub fn generate(dir: &Path, preset: Preset, _cook: Cook) -> Result<Vec<Source>, BenchError> {
    let document = dir.join("trees.ron");
    let trees: BenchTrees = read_document(&document)?;
    let atlas = trees.presets.get(preset).atlas;
    if !atlas.is_power_of_two() || !(64..=2048).contains(&atlas) {
        return Err(BenchError::Invalid {
            path: document,
            why: format!("{preset}'s atlas is {atlas}: a power of two from 64 to 2048"),
        });
    }
    let mut sources = Vec::new();
    for species in species(dir)? {
        species_sources(&species, atlas, &mut sources)?;
    }
    Ok(sources)
}

/// `species`' sources, its atlas `atlas` a side.
pub fn species_sources(
    species: &TreeSpecies,
    atlas: u32,
    sources: &mut Vec<Source>,
) -> Result<(), BenchError> {
    species_sources_as(species, atlas, &|path| asset_id(PART, path), sources)
}

/// [`species_sources`], each found by the ID `id_of` gives its path: the benchmark's, or a game's own plant's
/// ([`crate::plant`], M6 G8).
pub(crate) fn species_sources_as(
    species: &TreeSpecies,
    atlas: u32,
    id_of: &dyn Fn(&str) -> AssetId,
    sources: &mut Vec<Source>,
) -> Result<(), BenchError> {
    let id = |name: &str| id_of(&path(species, name));
    let atlas_id = id("leaves.png");
    let materials = [(BARK_SLOT, id("bark.material.ron")), (LEAVES_SLOT, id("leaves.material.ron"))];
    // All ages draw from the same atlas and cut their cards to the same outlines.
    let outlines = tree::atlas::outlines(species);
    for age in 0..species.ages.len() {
        let skeleton = tree::grow::grow(species, age);
        let mesh = MeshSettings {
            lods: LodSettings::none(),
            materials: materials.iter().map(|&(slot, id)| (slot.to_owned(), id)).collect(),
            foliage: Some(species.foliage(age)),
            ..MeshSettings::default()
        };
        let model = plant_model(
            model_path(species, age),
            tree::mesh::tree_glb_with_outlines(species, age, &skeleton, &outlines)?,
            mesh,
            "increase leaves.cards or reduce the age's clumps or card size",
        )?;
        sources.push(model.with_budget(Budget { role: Some(Role::Tree), waive: Vec::new() }));
    }
    // Painted as asked, and stored on each cook at most at the tree row's side.
    sources.push(Source::asset(
        path(species, "leaves.png"),
        tree::atlas::atlas_png(species, atlas)?,
        ImportSettings::Texture(TextureSettings {
            class: TextureClass::Color(ColorSettings::default()),
            max_size: Role::Tree.map_cap(atlas),
        }),
    ));
    for (name, material) in [
        ("bark.material.ron", species.bark_material()),
        ("leaves.material.ron", species.leaves_material(atlas_id)),
    ] {
        material.validate().map_err(|error| BenchError::Invalid {
            path: path(species, name).into(),
            why: format!("{error:#}"),
        })?;
        sources.push(Source::asset(
            path(species, name),
            document_bytes(&material),
            ImportSettings::Material(MaterialSettings::default()),
        ));
    }
    Ok(())
}

/// Trees and vines request thinner levels in their generated sidecars. Run the actual bake
/// before publishing any source so the welds, clumps and card sizes match the cook's.
pub(super) fn plant_model(
    path: String,
    bytes: Vec<u8>,
    settings: MeshSettings,
    hint: &str,
) -> Result<Source, BenchError> {
    if let Some(bake) = &settings.foliage
        && !bake.levels.is_empty()
    {
        let invalid = |why| BenchError::Invalid { path: path.clone().into(), why };
        let mut mesh =
            crate::import::gltf::import_slice(&bytes, None).map_err(|error| invalid(format!("{error:#}")))?;
        foliage::bake(&mut mesh, bake, settings.outline.weld_tolerance()).map_err(|error| match error {
            FoliageError::CoarseCards { clump, cards, piece, radius } => invalid(format!(
                "cannot thin clump {clump} with {cards} cards (largest radius {piece:.2} m, \
                     clump radius {radius:.2} m). To generate levels, {hint}"
            )),
            other => invalid(other.to_string()),
        })?;
    }
    Ok(Source::asset(path, bytes, ImportSettings::Gltf(settings)))
}
