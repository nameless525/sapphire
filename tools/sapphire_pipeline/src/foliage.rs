//! Foliage documents (M6 G1a): `.foliage.ron` cooked to `.sfoliage`, the kinds a zone's scatter sets draw.
//!
//! The document, its checks and placement are `sapphire_zone`'s ([`sapphire_zone::foliage`]). This module places
//! the document in the cook: a source with a sidecar like any asset (`importer: Foliage(())`) whose own asset is
//! its kinds, each with the mesh it draws, which the cook holds to a static mesh of the tree. A zone names a
//! foliage document by its sidecar's ID (`foliage`), and its scatter sets, a sub-asset a cell, cook with the
//! zone ([`crate::zone::scatter`]), since where a plant stands is the zone's ground.

use std::path::{Path, PathBuf};

use sapphire_assets::AssetId;
use sapphire_assets::texture::AstcBlock;
use sapphire_zone::foliage::FoliageModel;
use sapphire_zone::{Foliage, FoliageDocument, ZoneError};
use serde::{Deserialize, Serialize};

use crate::bake::foliage::impostor::{self, Atlas};
use crate::cache::Stage;
use crate::cook::Cook;
use crate::import::image::{ChannelLayout, SourceImage};
use crate::material::TextureKind;
use crate::texture::{
    self, ColorSettings, CookedTexture, MaskChannels, MaskSettings, TextureClass, TextureError,
    TextureSettings,
};

/// Reads and checks the document. Bump the version whenever that changes output for the same document.
pub const IMPORTER: Stage = Stage { name: "foliage document", version: 1 };

/// The `.sfoliage` writer. Bump the version whenever it changes output for the same document.
pub const COOKER: Stage = Stage { name: "sfoliage", version: 2 };

/// What a foliage document's source's file name ends with.
pub const SOURCE_SUFFIX: &str = ".foliage.ron";

/// Reads and checks a tile of strokes, which its zone reads (M6 G7). Bump the version whenever that changes output
/// for the same tile.
pub const TILE_IMPORTER: Stage = Stage { name: "foliage tile", version: 1 };

/// Import settings for a tile of foliage strokes (`.foliagetile`, M6 G7): none. It has no asset of its own: the
/// zone whose foliage document names it reads it into that cell's scatter set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FoliageTileSettings {}

/// Whether `path` names a tile of foliage strokes.
pub fn is_tile_source(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.to_ascii_lowercase().ends_with(sapphire_zone::foliage::edit::TILE_SUFFIX))
}

/// Import settings for foliage documents: none yet. A struct, so settings can join without changing existing
/// sidecars. Not the mesh importer's `foliage` settings (M1 W6), which say how a plant's mesh shades.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FoliageDocumentSettings {}

/// A foliage document that can't cook.
#[derive(Debug, thiserror::Error)]
pub enum FoliageCookError {
    #[error("the document isn't UTF-8")]
    Encoding(#[from] std::str::Utf8Error),
    /// The document doesn't read, or a field of it is wrong: the error names it.
    #[error(transparent)]
    Document(#[from] ZoneError),
}

/// Whether `path` names a foliage document's source.
pub fn is_source(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.to_ascii_lowercase().ends_with(SOURCE_SUFFIX))
}

/// The cooked file a source at `relative` writes: `grove.foliage.ron` → `grove.sfoliage`.
pub fn output_path(relative: &Path, extension: &str) -> PathBuf {
    let stem = crate::meta::source_stem(relative, SOURCE_SUFFIX);
    relative.with_file_name(format!("{stem}.{extension}"))
}

/// Reads and checks a document's bytes.
pub fn read(bytes: &[u8]) -> Result<FoliageDocument, FoliageCookError> {
    Ok(FoliageDocument::from_ron(std::str::from_utf8(bytes)?)?)
}

/// Cooks the bytes of the document whose sidecar's ID is `id`: its kinds, each tree naming its impostor atlas and
/// each naming a palette resolved against `palettes` of its model (its material slots' palettes' names, slot by slot,
/// none for a slot of another family, M6 G4b), read again through the runtime's check.
pub fn cook(
    bytes: &[u8],
    id: AssetId,
    palettes: impl Fn(FoliageModel) -> Vec<Vec<String>>,
) -> Result<Vec<u8>, FoliageCookError> {
    let cooked = read(bytes)?.cook(id, palettes)?.to_cooked()?;
    Foliage::read(&cooked)?;
    Ok(cooked.into_vec())
}

/// Bakes a tree kind's impostor atlas (M6 W16, [`crate::bake::foliage::impostor`]) beside its document. Bump the version whenever
/// that changes output for the same mesh and materials: 2 since M6 W16b, whose desktop cook splits a map into a
/// tail and the level above it; 3 since M6 W16d, whose levels filter each view's cell alone and keep its coverage.
/// 4: sample procedural colour maps at each hit.
/// 5: keep parallel rays on box faces.
/// 6: filter object-space normals through dilation and mip generation.
pub const ATLAS_IMPORTER: Stage = Stage { name: "foliage impostor", version: 6 };

/// One map of a tree kind's impostor atlas: a texture of its own, a sub-asset of the kind's foliage document
/// ([`sapphire_zone::foliage::ImpostorAtlas`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AtlasMap {
    /// The albedo with coverage: sRGB colour.
    Albedo,
    /// The volume normal, occlusion and depth: linear data in four channels.
    Surface,
}

impl AtlasMap {
    pub const ALL: [Self; 2] = [Self::Albedo, Self::Surface];

    /// Its name in its sub-asset's part and its file's.
    pub fn name(self) -> &'static str {
        match self {
            Self::Albedo => "albedo",
            Self::Surface => "surface",
        }
    }

    /// What it cooks as.
    pub fn kind(self) -> TextureKind {
        match self {
            Self::Albedo => TextureKind::Color,
            Self::Surface => TextureKind::Mask,
        }
    }

    /// How it cooks: its class with levels, so a far canopy reads a filtered view.
    pub fn settings(self) -> TextureSettings {
        let astc_block = AstcBlock::B4x4;
        TextureSettings::from(match self {
            Self::Albedo => TextureClass::Color(ColorSettings { mips: true, astc_block }),
            Self::Surface => {
                TextureClass::Mask(MaskSettings { mips: true, channels: MaskChannels::Four, astc_block })
            }
        })
    }

    /// Its place in [`Self::ALL`].
    pub fn index(self) -> usize {
        match self {
            Self::Albedo => 0,
            Self::Surface => 1,
        }
    }

    /// Cooks it from `atlas`, taking its texels out of it, on `cook`: as the cook's other textures of its class, but
    /// for its levels, each view's cell filtered alone and the albedo's coverage kept (M6 W16d,
    /// [`crate::bake::foliage::impostor::levels`]).
    pub fn cook(self, atlas: &mut Atlas, cook: Cook) -> Result<CookedTexture, TextureError> {
        let image = self.take_image(atlas);
        texture::cook_with_chain(&image, &self.settings(), cook, |level0, filter, count| {
            impostor::levels(level0, filter, count, self == Self::Albedo)
        })
    }

    /// Its texels of `atlas`, taken out of it, as an image the texture cook reads (M6 W16b: one cast feeds both
    /// maps, and each map's texels are held once).
    pub fn take_image(self, atlas: &mut Atlas) -> SourceImage {
        let pixels = match self {
            Self::Albedo => std::mem::take(&mut atlas.albedo),
            Self::Surface => std::mem::take(&mut atlas.surface),
        };
        SourceImage::new(atlas.size, atlas.size, ChannelLayout::Rgba, pixels).expect("an atlas is whole")
    }
}

/// The levels of a map of an impostor atlas on `cook` above the phones' side (M6 W16b): 1 on the desktops' cook,
/// 0 on the phones'. The cook splits them off above the map's tail as level assets of their own, so a tier that
/// takes its atlases from half the cook's side ([`sapphire_assets::texture::AtlasTop::Half`]: Desktop-Low) never
/// reads them from the pack, and the tail is the phones' atlas.
pub fn atlas_levels_above(cook: Cook) -> u32 {
    atlas_size(cook).ilog2() - atlas_size(Cook::Mobile).ilog2()
}

/// The texels a side of an impostor atlas on `cook`: 2048 on the desktops' (spec §3.4's tree atlases), 1024 on
/// the phones'.
pub fn atlas_size(cook: Cook) -> u32 {
    match cook {
        Cook::Desktop => 2048,
        Cook::Mobile => 1024,
    }
}

/// The bytes of one kind's atlas on `cook`: two maps of a byte a texel (BC7, or ASTC 4×4) with their levels.
pub fn atlas_bytes(cook: Cook) -> u64 {
    let side = u64::from(atlas_size(cook));
    2 * side * side * 4 / 3
}

/// The most a zone's atlases may hold on `cook`: spec §3.4's row, 64 MiB on the desktops' and 16 on the phones'.
pub fn atlas_budget(cook: Cook) -> u64 {
    match cook {
        Cook::Desktop => 64 << 20,
        Cook::Mobile => 16 << 20,
    }
}

/// The kinds of a document's bytes that ask for an impostor atlas, in order, with their meshes: refused when
/// their atlases would hold more than `cook`'s budget.
pub fn impostor_kinds(bytes: &[u8], cook: Cook) -> Result<Vec<(String, AssetId)>, FoliageCookError> {
    let document = read(bytes)?;
    let kinds: Vec<_> = document.kinds.iter().filter(|kind| kind.impostor).collect();
    let bytes = kinds.len() as u64 * atlas_bytes(cook);
    if bytes > atlas_budget(cook) {
        let problem = format!(
            "{} kinds' impostor atlases hold {} MiB on the {cook:?} cook, more than the {} MiB a zone's atlases may \
             hold (spec §3.4): ask for fewer",
            kinds.len(),
            bytes >> 20,
            atlas_budget(cook) >> 20
        );
        return Err(ZoneError::Invalid { field: "kinds".to_owned(), problem }.into());
    }
    Ok(kinds.iter().map(|kind| (kind.name.clone(), kind.model.mesh())).collect())
}

#[cfg(test)]
mod tests {
    use sapphire_zone::FOLIAGE_EXTENSION;

    use super::*;

    const GROVE: &[u8] = include_bytes!("../../../crates/sapphire_zone/testdata/grove.foliage.ron");
    const GROVE_ID: AssetId = AssetId::from_text("0f6c2b1e-4d3a-4e5f-9a8b-7c6d5e4f3a2b");

    #[test]
    fn a_source_is_known_by_its_whole_suffix() {
        assert!(is_source(Path::new("wood/grove.foliage.ron")));
        assert!(is_source(Path::new("GROVE.FOLIAGE.RON")));
        assert!(!is_source(Path::new("foliage.ron")));
        assert_eq!(
            output_path(Path::new("wood/grove.foliage.ron"), FOLIAGE_EXTENSION),
            Path::new("wood/grove.sfoliage")
        );
    }

    #[test]
    fn a_document_cooks_to_its_kinds_and_the_same_bytes_twice() {
        let cooked = cook(GROVE, GROVE_ID, |_| Vec::new()).expect("cooks");
        assert_eq!(cooked, cook(GROVE, GROVE_ID, |_| Vec::new()).expect("cooks"));
        assert_eq!(sapphire_zone::foliage::MAX_PALETTES, sapphire_assets::material::MAX_PALETTES);
        let mut aligned: sapphire_serialize::cooked::AlignedVec =
            sapphire_serialize::cooked::AlignedVec::new();
        aligned.extend_from_slice(&cooked);
        let foliage = Foliage::read(&aligned).expect("reads");
        let names: Vec<&str> = foliage.kinds.iter().map(|kind| kind.name.as_str()).collect();
        assert_eq!(names, ["oak", "fern", "clump"]);
        assert_eq!(foliage.meshes().len(), 3);
        // The tree that opts in alone has an impostor atlas, named by the document's ID and its name.
        let atlases: Vec<_> =
            foliage.kinds.iter().map(|kind| kind.impostor.as_ref().map(|a| a.to_native())).collect();
        let oak = sapphire_zone::foliage::ImpostorAtlas::of(GROVE_ID, "oak");
        assert_eq!(atlases, [Some(oak), None, None]);
        assert_eq!(foliage.impostor_textures(), [oak.albedo, oak.surface]);
        for cook in [Cook::Desktop, Cook::Mobile] {
            let kinds = impostor_kinds(GROVE, cook).unwrap();
            assert_eq!(kinds.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["oak"]);
        }
    }

    #[test]
    fn a_zones_six_impostor_kinds_fill_each_cooks_budget_and_no_more() {
        // Spec §3.4: 6 kinds a zone, 64 MiB on the desktops' cook and 16 on the phones'. The document refuses a
        // seventh kind; a larger atlas would be refused by the cook's budget, in words.
        let max = sapphire_zone::foliage::MAX_IMPOSTOR_KINDS as u64;
        for cook in [Cook::Desktop, Cook::Mobile] {
            assert!(max * atlas_bytes(cook) <= atlas_budget(cook), "{cook:?}");
            assert!((max + 1) * atlas_bytes(cook) > atlas_budget(cook), "{cook:?}");
        }
        let text = std::str::from_utf8(GROVE).unwrap();
        let oak = r#"(name: "oak", model: Tree("2b0f0d43-6d4e-4b59-9b1f-5f3c6f0b8e21"), shed: Some((effect: "falling_leaf", per_second: 0.4, burst: 6)), impostor: true),"#;
        let seven: String = (0..7)
            .map(|index| oak.replace("\"oak\"", &format!("\"elm{index}\"")))
            .collect::<Vec<_>>()
            .join("\n");
        let crowded = text.replacen(oak, &format!("{oak}\n{seven}"), 1);
        let error = impostor_kinds(crowded.as_bytes(), Cook::Desktop).expect_err("refused").to_string();
        assert!(error.contains("more than the 6 a zone holds"), "{error}");
    }

    #[test]
    fn a_malformed_document_is_refused_by_its_field() {
        let text = std::str::from_utf8(GROVE).unwrap().replace("spacing: 4.0", "spacing: -4.0");
        let error = cook(text.as_bytes(), GROVE_ID, |_| Vec::new()).expect_err("refused").to_string();
        assert!(error.contains("rules[0].spacing"), "{error}");
    }
}
