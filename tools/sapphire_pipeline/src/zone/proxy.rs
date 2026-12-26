//! Far cells' proxies' material (M6 J7b): one environment material for every proxy of a zone, so a far cell
//! draws once in each view that draws it.
//!
//! A cell's instances draw a call a material: a far cell of the district holds a dozen or more. Its proxy
//! instead draws through one material, the zone's **proxy material** (`<zone>.proxy.smat`), whose colour and
//! mask maps are two small **palettes** (`<zone>.proxy.color.ktx2`, `<zone>.proxy.mask.ktx2`): a tile of
//! [`TILE`] × [`TILE`] texels for each material any of the zone's proxies draws ([`ZonePlan::proxy_palette`],
//! ascending by ID), holding that material's base colour times its colour map's mean, and its mask map's mean
//! (white without one). Each vertex of a proxy reads its own material's tile at its centre ([`palette_uv`]),
//! whatever UVs its source had. Tiles are whole blocks on every cook (BC7's 4×4 and the phones' ASTC 4×4), and the
//! palettes keep no levels, so a tile's texels are its colour alone at any distance.
//!
//! The proxy material is the materials' shared document, their colour, maps and normal strength aside: they
//! must agree in everything else (alpha, roughness and its range, metallic, the specular clamp, the wrap, the
//! terminator, the shadow tint, distance stylization, emission, porosity and puddles), all be the environment
//! family's and opaque, and have no emission map; anything else refuses the zone's proxies, naming the material
//! and the field. The district's materials share one document by construction (`bench::district`).
//!
//! What the far look loses against the instances: the maps' texture and the normal map's relief, which at 64 m
//! is a texel or less of a pixel; each material's colour and mask stay, as their means. The
//! [module docs](super#far-cells-proxies) say how a proxy's geometry is made.
//!
//! [`ZonePlan::proxy_palette`]: super::ZonePlan::proxy_palette

use sapphire_assets::AssetId;
use sapphire_assets::material::{AlphaMode, AnyMaterialDocument, EnvironmentMaterial};
use sapphire_assets::texture::AstcBlock;

use crate::assembly;
use crate::cache::Stage;
use crate::import::image::{ChannelLayout, SourceImage};
use crate::material::{self, TextureKind};
use crate::meta::ImportSettings;
use crate::procedural::{ProceduralTexture, SurfaceMap};
use crate::sources::HeldSource;
use crate::texture::{self, ColorSettings, MaskChannels, MaskSettings, TextureClass, TextureSettings};

/// Merging a cell's proxy and building its chain (`ZonePlan::merge_proxy`, `optimize::optimize_far`), as cache
/// keys know it. Bump the version whenever its output changes for the same inputs. The assembly importer's version is in
/// it, as in a cell's (`CELL_IMPORTER`): a proxy is made of its triangles, whichever importer a source names.
pub const PROXY_IMPORTER: Stage =
    Stage { name: "zone proxy", version: (10 << 28) | assembly::IMPORTER.version };
// Past 15 the top bits would fall off, and 16 be 0 again: make room below them first.
const _: () = assert!(PROXY_IMPORTER.version >> 28 == 10 && assembly::IMPORTER.version < 1 << 28);

/// Making a palette from its materials' documents and maps, as cache keys know it. Bump the version whenever its
/// texels change for the same inputs.
pub const PALETTE_IMPORTER: Stage = Stage { name: "proxy palette", version: 2 };

/// Making the proxy material from its materials' documents, as cache keys know it.
pub const MATERIAL_IMPORTER: Stage = Stage { name: "proxy material", version: 1 };

/// A palette tile's side, in texels: one block of BC7 and of the phones' ASTC 4×4.
pub const TILE: u32 = 4;

/// The size a procedural map is rasterized at for its mean: its surface reads the same at any size
/// ([`crate::procedural`]), so a smaller one gives the same mean for a sixty-fourth of a 2K map's work.
const MEAN_SIZE: u32 = 256;

/// The name of the proxy material's sub-asset, which its ID is derived from.
pub const MATERIAL_NAME: &str = "proxy/material";

/// The slot a proxy's one submesh draws in.
pub const SLOT: &str = "proxy";

/// A palette: the proxy material's colour or mask map.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PaletteMap {
    Color,
    Mask,
}

impl PaletteMap {
    pub const ALL: [Self; 2] = [Self::Color, Self::Mask];

    /// Its name in its sub-asset's name and file: `proxy/color`, `town.proxy.color.ktx2`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Color => "color",
            Self::Mask => "mask",
        }
    }

    /// What it cooks as.
    pub fn kind(self) -> TextureKind {
        match self {
            Self::Color => TextureKind::Color,
            Self::Mask => TextureKind::Mask,
        }
    }

    /// How it cooks: its class with no levels, ASTC 4×4 on the phones' cook, so each tile is a block.
    pub fn settings(self) -> TextureSettings {
        let class = match self {
            Self::Color => TextureClass::Color(ColorSettings { mips: false, astc_block: AstcBlock::B4x4 }),
            Self::Mask => TextureClass::Mask(MaskSettings {
                mips: false,
                channels: MaskChannels::Four,
                astc_block: AstcBlock::B4x4,
            }),
        };
        TextureSettings::from(class)
    }

    /// The name of its sub-asset, which its ID is derived from.
    pub fn sub_asset(self) -> String {
        format!("proxy/{}", self.name())
    }
}

/// Tiles on a side of a palette of `count` materials: the least square that holds them.
fn side(count: usize) -> u32 {
    let mut side = 1u32;
    while (side as usize) * (side as usize) < count {
        side += 1;
    }
    side
}

/// Where a proxy's vertex of the palette's `index`th of `count` materials reads its tile: the tile's centre,
/// where a bilinear read takes its four middle texels, all the tile's.
pub fn palette_uv(index: usize, count: usize) -> [f32; 2] {
    let side = side(count);
    let (column, row) = (index as u32 % side, index as u32 / side);
    let texels = (side * TILE) as f32;
    let centre = |tile: u32| (tile * TILE + TILE / 2) as f32 / texels;
    [centre(column), centre(row)]
}

/// What a material is to its proxies: its colour (base colour times its map's mean, linear) and its mask's mean.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaletteEntry {
    pub color: [f32; 3],
    pub mask: [f32; 4],
}

/// A palette's image: each entry's tile, in the order of [`palette_uv`], the tiles past the last black.
pub fn image(entries: &[PaletteEntry], map: PaletteMap) -> SourceImage {
    let side = side(entries.len());
    let width = side * TILE;
    let pixels = (0..width * width)
        .map(|texel| {
            let (x, y) = (texel % width, texel / width);
            let tile = ((y / TILE) * side + x / TILE) as usize;
            match (entries.get(tile), map) {
                (Some(entry), PaletteMap::Color) => [entry.color[0], entry.color[1], entry.color[2], 1.0],
                (Some(entry), PaletteMap::Mask) => entry.mask,
                (None, _) => [0.0, 0.0, 0.0, 1.0],
            }
        })
        .collect();
    SourceImage::new(width, width, ChannelLayout::Rgba, pixels).expect("a texel a pixel")
}

/// Finds a source by its ID.
pub type Lookup<'a> = dyn Fn(AssetId) -> Option<HeldSource<'a>> + 'a;

/// The environment material document `id` names, or why a proxy can't draw it.
pub fn document(id: AssetId, lookup: &Lookup<'_>) -> Result<EnvironmentMaterial, String> {
    let source = lookup(id).filter(|source| matches!(source.meta.importer, ImportSettings::Material(_)));
    let source = source.ok_or_else(|| format!("{id} isn't a material document of this content tree"))?;
    let bytes = source.bytes().map_err(|error| format!("{}: {error}", source.path.display()))?;
    let document = material::read(&bytes).map_err(|error| format!("{}: {error}", source.path.display()))?;
    let AnyMaterialDocument::Environment(document) = document else {
        return Err(format!(
            "{} isn't an environment material, and a proxy draws only those",
            source.path.display()
        ));
    };
    if document.alpha != AlphaMode::Opaque {
        return Err(format!(
            "{} isn't opaque, and a proxy draws only opaque surfaces",
            source.path.display()
        ));
    }
    if document.emission_map.is_some() {
        return Err(format!("{} has an emission map, which a proxy can't draw", source.path.display()));
    }
    Ok(document)
}

/// The proxy material's document, from the palette's materials' (in palette order, at least one): theirs with
/// the palettes for maps, or the first field one differs from the first in, and which.
pub fn shared(
    documents: &[EnvironmentMaterial],
    color: AssetId,
    mask: AssetId,
) -> Result<EnvironmentMaterial, (usize, &'static str)> {
    let far = |document: &EnvironmentMaterial| EnvironmentMaterial {
        base_color: [1.0; 4],
        base_color_map: None,
        mask_map: None,
        normal_map: None,
        normal_strength: 1.0,
        ..document.clone()
    };
    let first = far(&documents[0]);
    for (index, document) in documents.iter().enumerate().skip(1) {
        if let Some(field) = differs(&first, &far(document)) {
            return Err((index, field));
        }
    }
    Ok(EnvironmentMaterial { base_color_map: Some(color), mask_map: Some(mask), ..first })
}

/// The first field `a` and `b` differ in past their colour and maps, if any. Both are taken apart whole, so a
/// field the environment family gains fails to compile here until it is compared or set aside.
fn differs(a: &EnvironmentMaterial, b: &EnvironmentMaterial) -> Option<&'static str> {
    let EnvironmentMaterial {
        base_color: _,
        base_color_map: _,
        alpha,
        normal_map: _,
        normal_strength: _,
        mask_map: _,
        roughness,
        metallic,
        roughness_range,
        specular_clamp,
        wrap,
        terminator,
        shadow_tint,
        distance,
        emission,
        emission_map,
        emission_steady,
        porosity,
        puddles,
    } = a;
    let EnvironmentMaterial {
        base_color: _,
        base_color_map: _,
        alpha: b_alpha,
        normal_map: _,
        normal_strength: _,
        mask_map: _,
        roughness: b_roughness,
        metallic: b_metallic,
        roughness_range: b_roughness_range,
        specular_clamp: b_specular_clamp,
        wrap: b_wrap,
        terminator: b_terminator,
        shadow_tint: b_shadow_tint,
        distance: b_distance,
        emission: b_emission,
        emission_map: b_emission_map,
        emission_steady: b_emission_steady,
        porosity: b_porosity,
        puddles: b_puddles,
    } = b;
    let fields: [(&'static str, bool); 14] = [
        ("alpha", alpha == b_alpha),
        ("roughness", roughness == b_roughness),
        ("metallic", metallic == b_metallic),
        ("roughness_range", roughness_range == b_roughness_range),
        ("specular_clamp", specular_clamp == b_specular_clamp),
        ("wrap", wrap == b_wrap),
        ("terminator", terminator == b_terminator),
        ("shadow_tint", shadow_tint == b_shadow_tint),
        ("distance", distance == b_distance),
        ("emission", emission == b_emission),
        ("emission_map", emission_map == b_emission_map),
        ("emission_steady", emission_steady == b_emission_steady),
        ("porosity", porosity == b_porosity),
        ("puddles", puddles == b_puddles),
    ];
    fields.iter().find(|(_, same)| !same).map(|&(field, _)| field)
}

/// A material's palette entry: its base colour times its colour map's mean, and its mask map's mean, each map
/// read as its source generates it.
pub fn entry(document: &EnvironmentMaterial, lookup: &Lookup<'_>) -> Result<PaletteEntry, String> {
    let base = document.base_color;
    let color = match document.base_color_map {
        Some(map) => mean(map, SurfaceMap::Color, lookup)?,
        None => [1.0; 4],
    };
    let mask = match document.mask_map {
        Some(map) => mean(map, SurfaceMap::Mask, lookup)?,
        None => [1.0; 4],
    };
    Ok(PaletteEntry { color: [0, 1, 2].map(|channel| base[channel] * color[channel]), mask })
}

/// The mean of the map `id` over its texels, as its source generates it: a texture's decoded image, or a
/// procedural texture's `map` at [`MEAN_SIZE`].
fn mean(id: AssetId, map: SurfaceMap, lookup: &Lookup<'_>) -> Result<[f32; 4], String> {
    let source = lookup(id).ok_or_else(|| format!("its map {id} isn't a source of this content tree"))?;
    let path = &source.path;
    let bytes = source.bytes().map_err(|error| format!("{}: {error}", path.display()))?;
    let image = match &source.meta.importer {
        ImportSettings::Texture(settings) => {
            let image = texture::import(path, &bytes, settings)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            if map == SurfaceMap::Mask && image.layout != ChannelLayout::Rgba {
                return Err(format!("{}: a proxy reads a mask of four channels", path.display()));
            }
            image
        }
        ImportSettings::ProceduralTexture(_) => {
            let document =
                ProceduralTexture::read(&bytes).map_err(|error| format!("{}: {error}", path.display()))?;
            let smaller = ProceduralTexture { size: document.size.min(MEAN_SIZE), ..document.clone() };
            if smaller.check().is_ok() { smaller } else { document }.rasterize(map)
        }
        _ => return Err(format!("{} isn't a texture or a procedural texture", path.display())),
    };
    Ok(mean_texel(&image, map))
}

/// The colour encoder stores each linear RGB component in the unit interval, even for
/// an EXR. Clipping only the final mean would let a bright texel wash out a darker one.
fn mean_texel(image: &SourceImage, map: SurfaceMap) -> [f32; 4] {
    let mut sum = [0.0f64; 4];
    for mut pixel in image.pixels.iter().copied() {
        if map == SurfaceMap::Color {
            for value in &mut pixel[..3] {
                *value = value.clamp(0.0, 1.0);
            }
        }
        for (sum, value) in sum.iter_mut().zip(pixel) {
            *sum += f64::from(value);
        }
    }
    let count = image.pixels.len().max(1) as f64;
    sum.map(|sum| (sum / count) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proxy_colour_means_clip_each_float_sample_like_the_encoder() {
        use image::{ImageFormat, Rgb, Rgb32FImage};
        use std::io::Cursor;
        use std::path::Path;

        let source =
            Rgb32FImage::from_fn(4, 4, |x, _| Rgb(if x < 2 { [0.0, 0.25, -0.5] } else { [2.0, 0.75, 1.0] }));
        let mut bytes = Cursor::new(Vec::new());
        source.write_to(&mut bytes, ImageFormat::OpenExr).unwrap();
        let settings = TextureSettings::from(TextureClass::Color(ColorSettings::default()));
        let image = texture::import(Path::new("proxy.exr"), bytes.get_ref(), &settings).unwrap();
        assert_eq!(mean_texel(&image, SurfaceMap::Color), [0.5, 0.5, 0.5, 1.0]);
        assert_eq!(mean_texel(&image, SurfaceMap::Mask), [1.0, 0.5, 0.25, 1.0]);
    }

    #[test]
    fn each_tile_is_read_at_its_centre_and_holds_its_entry_alone() {
        let entries: Vec<PaletteEntry> = (0..5)
            .map(|index| PaletteEntry {
                color: [index as f32 / 8.0, 0.5, 0.25],
                mask: [1.0, 0.5, 0.25, index as f32 / 8.0],
            })
            .collect();
        // Five tiles take a square of three a side, 12 texels.
        let color = image(&entries, PaletteMap::Color);
        assert_eq!((color.width, color.height), (12, 12));
        for (index, entry) in entries.iter().enumerate() {
            let [u, v] = palette_uv(index, entries.len());
            // The four texels about the centre a bilinear read takes, and the whole tile, are the entry's.
            let (x, y) = ((u * 12.0) as u32, (v * 12.0) as u32);
            assert_eq!((x % TILE, y % TILE), (TILE / 2, TILE / 2), "{index}: on the tile's middle corner");
            for texel in (0..TILE * TILE).map(|texel| ((x - 2 + texel % TILE), (y - 2 + texel / TILE))) {
                let pixel = color.pixels[(texel.1 * 12 + texel.0) as usize];
                assert_eq!(
                    pixel,
                    [entry.color[0], entry.color[1], entry.color[2], 1.0],
                    "{index}: {texel:?}"
                );
            }
        }
        assert_eq!(image(&entries, PaletteMap::Mask).pixels[0], entries[0].mask);
        assert_eq!(palette_uv(0, 1), [0.5, 0.5], "one material: one tile");
    }

    #[test]
    fn a_zones_proxies_hold_an_eighth_of_the_cooks_meshes_pool_at_most() {
        use crate::cook::Cook;
        const MIB: u64 = 1024 * 1024;
        assert_eq!(super::super::proxies_over_budget(64, 48 * MIB, Cook::Desktop), None);
        let over = super::super::proxies_over_budget(64, 48 * MIB + 1, Cook::Desktop).unwrap();
        assert!(over.contains("64 proxies hold 48.0 MiB, past the 48.0 MiB"), "{over}");
        assert!(
            super::super::proxies_over_budget(64, 25 * MIB, Cook::Mobile)
                .unwrap()
                .contains("past the 24.0 MiB")
        );
    }

    #[test]
    fn materials_share_a_document_but_for_their_colour_and_maps() {
        let (color, mask) = (AssetId::from_bytes([1; 16]), AssetId::from_bytes([2; 16]));
        let a = EnvironmentMaterial {
            base_color: [0.5, 0.2, 0.1, 1.0],
            normal_map: Some(mask),
            ..Default::default()
        };
        let b =
            EnvironmentMaterial { base_color_map: Some(color), normal_strength: 0.5, ..Default::default() };
        let far = shared(&[a.clone(), b], color, mask).unwrap();
        assert_eq!((far.base_color, far.normal_map), ([1.0; 4], None));
        assert_eq!((far.base_color_map, far.mask_map), (Some(color), Some(mask)));
        let wet = EnvironmentMaterial { porosity: Some(0.2), ..Default::default() };
        assert_eq!(shared(&[a.clone(), a, wet], color, mask), Err((2, "porosity")));
    }
}
