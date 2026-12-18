//! Terrain's sources in the cook (M6 W12a): the terrain document, its tiles and its layer table, and the
//! test-terrain generator.
//!
//! The formats and their checks are `sapphire_zone::terrain`'s. Three importers place them:
//!
//! - **`Terrain(())`**, a `.terrain.ron`: no asset of its own. A zone names it by `terrain`, and the zone's cook
//!   makes everything of it ([`crate::zone::terrain`]): a tile a cell in the presentation, the heights in the
//!   simulation.
//! - **`TerrainTile(())`**, a `.tile`: no asset of its own either. Its sidecar is its identity, which the terrain
//!   document names it by and an editor's binary documents open it by (T13a).
//! - **`TerrainLayers(())`**, a `.terrainlayers.ron`: its own asset, the cooked table (`.sterrainlayers`), which
//!   depends on its textures. On every cook each slot's textures (every layer's albedo, every layer's normal map)
//!   are held to one size, format and level count, as the cook made them, since W13a copies them into one array
//!   a slot.
//!
//! # The test terrain
//!
//! [`generate`] writes a terrain of hills, a valley, and a cliff over a rectangle of cells, on
//! [`det`]'s maths and integer rounding, with its tiles, a layer table of five layers (the fifth standing in for
//! the second on Mobile-Low) and the table's textures, each with its sidecar: the same bytes every run and on
//! every machine. Only cell (0, 0) can contain a hole. Nothing it writes is committed. A test writes the
//! files into a tree of its own.

use std::path::{Path, PathBuf};

use sapphire_assets::AssetId;
use sapphire_assets::material::{MaterialDocument, MaterialFamily, TerrainMaterial, TerrainSlope};
use sapphire_assets::texture::TextureDesc;
use sapphire_math::det;
use sapphire_zone::ZoneError;
use sapphire_zone::grid::CellCoord;
use sapphire_zone::grid::Grid;
use sapphire_zone::terrain::{
    CellRange, Control, HeightRange, LAYERS_SUFFIX, LayerTextures, TERRAIN_SUFFIX, TerrainDocument,
    TerrainLayer, TerrainLayers, TerrainLayersDocument, TerrainTileEntry, TileFile, tile::TILE_SUFFIX,
    tile_side,
};
use serde::{Deserialize, Serialize};

use crate::cache::Stage;
use crate::import::image::SourceImage;
use crate::material::MaterialSettings;
use crate::meta::{AssetMeta, ImportSettings, sidecar_path};
use crate::texture::{ColorSettings, NormalSettings, TextureClass, TextureSettings};

/// Reads and checks a terrain document. Bump the version whenever that changes output for the same document.
pub const DOCUMENT_IMPORTER: Stage = Stage { name: "terrain document", version: 1 };

/// Reads a tile. Bump the version whenever that changes output for the same tile.
pub const TILE_IMPORTER: Stage = Stage { name: "terrain tile", version: 1 };

/// Reads and checks a layer table. Bump the version whenever that changes output for the same document.
pub const LAYERS_IMPORTER: Stage = Stage { name: "terrain layers document", version: 1 };

/// The `.sterrainlayers` writer. Bump the version whenever it changes output for the same document.
pub const LAYERS_COOKER: Stage = Stage { name: "sterrainlayers", version: 2 };

/// Import settings for terrain documents, tiles and layer tables: none yet. Structs, so settings can join
/// without changing existing sidecars.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerrainSettings {}

/// See [`TerrainSettings`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerrainTileSettings {}

/// See [`TerrainSettings`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerrainLayersSettings {}

/// A layer table that can't cook.
#[derive(Debug, thiserror::Error)]
pub enum LayersCookError {
    #[error("the document isn't UTF-8")]
    Encoding(#[from] std::str::Utf8Error),
    /// The document doesn't read, or a field of it is wrong: the error names it.
    #[error(transparent)]
    Document(#[from] ZoneError),
    #[error("`{field}`: {id} isn't a texture of this content tree")]
    NotATexture { field: String, id: AssetId },
    #[error("`{field}`: {found}, and `{first}` is {expected}: a slot's textures share one size and format")]
    Mismatch { field: String, found: String, first: String, expected: String },
    #[error("`material`: {id} isn't a terrain material of this content tree, it's {found}")]
    NotATerrainMaterial { id: AssetId, found: String },
    #[error("texture {id}'s level {level} as this cook made it doesn't read: {problem}")]
    Level { id: AssetId, level: u32, problem: String },
    #[error(
        "`{field}`: texture {id} has no source image this cook can take its mean from (a texture or a procedural \
         texture): the grass ring's edge reads each layer's albedo's mean (M6 G4d)"
    )]
    NoAlbedoSource { field: String, id: AssetId },
    #[error("texture {id} as this cook made it doesn't read")]
    Cooked {
        id: AssetId,
        #[source]
        source: sapphire_assets::texture::TextureFormatError,
    },
}

fn ends_with(path: &Path, suffix: &str) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.to_ascii_lowercase().ends_with(suffix))
}

/// Whether `path` names a terrain document's source.
pub fn is_document_source(path: &Path) -> bool {
    ends_with(path, TERRAIN_SUFFIX)
}

/// Whether `path` names a tile's source.
pub fn is_tile_source(path: &Path) -> bool {
    ends_with(path, TILE_SUFFIX)
}

/// Whether `path` names a layer table's source.
pub fn is_layers_source(path: &Path) -> bool {
    ends_with(path, LAYERS_SUFFIX)
}

/// The cooked file a layer table at `relative` writes: `hills.terrainlayers.ron` → `hills.sterrainlayers`.
pub fn layers_output_path(relative: &Path, extension: &str) -> PathBuf {
    let name = relative.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    let stem = &name[..name.len().saturating_sub(LAYERS_SUFFIX.len())];
    relative.with_file_name(format!("{stem}.{extension}"))
}

/// Reads and checks a terrain document's bytes.
pub fn read_document(bytes: &[u8]) -> Result<TerrainDocument, ZoneError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| ZoneError::Invalid { field: "terrain".to_owned(), problem: "isn't UTF-8".to_owned() })?;
    TerrainDocument::from_ron(text)
}

/// Reads and checks a layer table's bytes.
pub fn read_layers(bytes: &[u8]) -> Result<TerrainLayersDocument, LayersCookError> {
    Ok(TerrainLayersDocument::from_ron(std::str::from_utf8(bytes)?)?)
}

/// What a cooked texture is, for a layer's slot: its format, its whole size, levels and channel mapping.
fn shape(desc: &TextureDesc) -> String {
    format!(
        "{}×{} {:?} with {} levels and swizzle {}",
        desc.width, desc.height, desc.format, desc.mip_level_count, desc.swizzle
    )
}

/// Cooks a layer table's bytes, holding each slot's textures, as `texture` gives each cooked one (its whole
/// shape and every level's bytes from the largest, or none for an ID that's no texture), to one shape, which the
/// table then holds whole (M6 W13b), and its material, as `material` gives its family (none for an ID that's no
/// material), to the terrain family.
pub fn cook_layers<'a>(
    bytes: &[u8],
    texture: impl Fn(AssetId) -> Option<(TextureDesc, &'a [u8])>,
    mean: impl Fn(AssetId) -> Option<[f32; 3]>,
    material: impl Fn(AssetId) -> Option<MaterialFamily>,
) -> Result<Vec<u8>, LayersCookError> {
    let document = read_layers(bytes)?;
    if let Some(id) = document.material {
        match material(id) {
            Some(MaterialFamily::Terrain) => {}
            found => {
                let found =
                    found.map_or("no material".to_owned(), |family| format!("a {} material", family.name()));
                return Err(LayersCookError::NotATerrainMaterial { id, found });
            }
        }
    }
    let mut slots = Vec::new();
    for slot in ["albedo", "normal"] {
        let mut first: Option<(String, TextureDesc)> = None;
        let mut layers = Vec::new();
        for (index, layer) in document.layers.iter().enumerate() {
            let id = if slot == "albedo" { layer.albedo } else { layer.normal };
            let field = format!("layers[{index}].{slot}");
            let (desc, levels) =
                texture(id).ok_or_else(|| LayersCookError::NotATexture { field: field.clone(), id })?;
            layers.push(levels.to_vec());
            match &first {
                None => first = Some((field, desc)),
                Some((first, expected)) if desc != *expected => {
                    return Err(LayersCookError::Mismatch {
                        field,
                        found: shape(&desc),
                        first: first.clone(),
                        expected: shape(expected),
                    });
                }
                Some(_) => {}
            }
        }
        let (_, desc) = first.expect("a table has a layer");
        slots.push(LayerTextures {
            format: desc.format.vk_format(),
            width: desc.width,
            height: desc.height,
            levels: desc.mip_level_count,
            swizzle: desc.swizzle.to_ktx(),
            layers,
        });
    }
    let [albedo, normal] = <[LayerTextures; 2]>::try_from(slots).expect("two slots");
    // Each layer's albedo's mean (M6 G4d), as `mean` took it from the albedo's source: a layer without one is
    // refused, never cooked white.
    let cooked = document
        .cook(albedo, normal, |index, layer| {
            mean(layer.albedo).ok_or_else(|| LayersCookError::NoAlbedoSource {
                field: format!("layers[{index}].albedo"),
                id: layer.albedo,
            })
        })?
        .to_cooked()?;
    TerrainLayers::read(&cooked)?;
    Ok(cooked.into_vec())
}

/// An albedo source's mean colour, linear RGB, each channel held to 0 to 1 (M6 G4d): what a terrain layer's
/// [`sapphire_zone::terrain::CookedTerrainLayer::mean`] is, from the image before compression, whose colour pixels
/// the import has already decoded from sRGB to linear.
pub fn albedo_mean(image: &SourceImage) -> [f32; 3] {
    let mut sum = [0.0f64; 3];
    for pixel in &image.pixels {
        for (total, channel) in sum.iter_mut().zip(pixel) {
            *total += f64::from(*channel);
        }
    }
    sum.map(|total| ((total / image.pixels.len().max(1) as f64) as f32).clamp(0.0, 1.0))
}

/// One file [`generate`] writes, and its sidecar's ID and importer, if it has one.
#[derive(Clone, Debug, PartialEq)]
pub struct Generated {
    /// From the folder it writes into, with `/` between parts.
    pub path: String,
    pub bytes: Vec<u8>,
    pub sidecar: (AssetId, ImportSettings),
}

/// The layers the test terrain paints, by index, and the colour of each one's albedo.
const LAYERS: [(&str, [u8; 3]); 5] = [
    ("grass", [96, 150, 72]),
    ("rock", [128, 122, 116]),
    ("sand", [214, 196, 150]),
    ("soil", [118, 88, 60]),
    ("scree", [150, 140, 128]),
];

/// The heights the test terrain spans, in metres.
const RANGE: HeightRange = HeightRange { min: -16.0, max: 48.0 };

/// The side of each generated texture, in texels.
const TEXTURE_SIDE: u32 = 64;

/// A stable ID for one of the test terrain `name`'s files.
fn generated_id(name: &str, file: &str) -> AssetId {
    let hash = blake3::hash(format!("sapphire test terrain {name} {file}").as_bytes());
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&hash.as_bytes()[..16]);
    AssetId::from_bytes(bytes)
}

/// The test terrain's ground at `(x, z)` metres, in metres: rolling hills, a valley along +Z through `valley`
/// on X, and a cliff 6 m high along `cliff` on X.
fn ground(x: f32, z: f32, valley: f32, cliff: f32) -> f32 {
    let hills = 6.0 * det::sin(x * 0.11) * det::cos(z * 0.07) + 3.0 * det::sin((x + z) * 0.05);
    let across = (x - valley) / 9.0;
    let valley = -10.0 * det::exp(-across * across);
    let cliff = if x >= cliff { 6.0 } else { 0.0 };
    8.0 + hills + valley + cliff
}

/// A height in metres as a tile's 16 bits over [`RANGE`], clamped to it.
fn quantize(height: f32) -> u16 {
    let unit = ((height - RANGE.min) / (RANGE.max - RANGE.min)).clamp(0.0, 1.0);
    (unit * f32::from(u16::MAX)).round() as u16
}

/// The test terrain `name` over `cells` of `grid` (see the [module docs](self#the-test-terrain)): its document
/// `<name>.terrain.ron`, a tile a cell `tiles/<name>.<x>.<z>.tile`, its table `<name>.terrainlayers.ron` and its
/// textures under `layers/`, each with its sidecar's ID and importer. The valley runs along the first column of
/// cells' middle and the cliff stands at the last column's middle. When the range includes cell (0, 0),
/// a 3 m × 2 m hole opens there at (4, 4), clipped to the cell on grids smaller than 8 m.
pub fn generate(name: &str, grid: Grid, cells: CellRange) -> Result<Vec<Generated>, ZoneError> {
    let side = tile_side(grid)
        .map_err(|problem| ZoneError::Invalid { field: "grid.cell_size".to_owned(), problem })?;
    let size = grid.cell_size;
    let valley = (cells.min[0] as f32 + 0.5) * size;
    let cliff = (cells.max[0] as f32 + 0.5) * size;
    let mut files = Vec::new();
    let mut layers = Vec::new();
    for (index, (layer, colour)) in LAYERS.iter().enumerate() {
        let albedo = format!("layers/{name}_{layer}_albedo.png");
        let normal = format!("layers/{name}_{layer}_normal.png");
        let color =
            ImportSettings::Texture(TextureSettings::from(TextureClass::Color(ColorSettings::default())));
        let flat =
            ImportSettings::Texture(TextureSettings::from(TextureClass::Normal(NormalSettings::default())));
        let shade =
            |i: u32, j: u32, base: u8| base.saturating_add((((i * 7 + j * 3) % 16) as u8).wrapping_mul(2));
        let albedo_png =
            png(|i, j| [shade(i, j, colour[0]), shade(i, j, colour[1]), shade(i, j, colour[2]), 255]);
        let normal_png = png(|_, _| [128, 128, 255, 255]);
        layers.push(TerrainLayer {
            name: (*layer).to_owned(),
            albedo: generated_id(name, &albedo),
            normal: generated_id(name, &normal),
            tiling: 4.0,
            low: (index >= 4).then_some(1),
            low_color: None,
        });
        files.push(Generated {
            sidecar: (generated_id(name, &albedo), color),
            path: albedo,
            bytes: albedo_png,
        });
        files.push(Generated {
            sidecar: (generated_id(name, &normal), flat),
            path: normal,
            bytes: normal_png,
        });
    }
    // Its look (M6 W13b): rock over the steep ground, the cliff's face.
    let material = TerrainMaterial {
        slope: Some(TerrainSlope { layer: 1, ..TerrainSlope::default() }),
        ..TerrainMaterial::default()
    };
    material
        .validate()
        .map_err(|error| ZoneError::Invalid { field: "material".to_owned(), problem: error.to_string() })?;
    let material_path = format!("{name}.ground.material.ron");
    let material_id = generated_id(name, &material_path);
    files.push(Generated {
        sidecar: (material_id, ImportSettings::Material(MaterialSettings::default())),
        bytes: sapphire_serialize::to_ron(&material).expect("a terrain material writes").into_bytes(),
        path: material_path,
    });
    let table = TerrainLayersDocument { layers, material: Some(material_id) };
    let table_path = format!("{name}{LAYERS_SUFFIX}");
    let table_id = generated_id(name, &table_path);
    let mut tiles = Vec::new();
    for cell in cells.iter() {
        let tile = generate_tile(cell, side, grid, valley, cliff);
        let path = format!("tiles/{name}.{}.{}{TILE_SUFFIX}", cell.x, cell.z);
        let id = generated_id(name, &path);
        tiles.push(TerrainTileEntry { cell: [cell.x, cell.z], tile: id, stand_in: None });
        files.push(Generated {
            sidecar: (id, ImportSettings::TerrainTile(TerrainTileSettings::default())),
            path,
            bytes: tile.to_bytes(),
        });
    }
    let document = TerrainDocument { spacing: 1.0, heights: RANGE, layers: table_id, cells, tiles };
    document.check()?;
    table.check()?;
    let text = |document: String| document.into_bytes();
    let path = format!("{name}{TERRAIN_SUFFIX}");
    files.push(Generated {
        sidecar: (generated_id(name, &path), ImportSettings::Terrain(TerrainSettings::default())),
        bytes: text(sapphire_serialize::to_ron(&document).expect("a terrain document writes")),
        path,
    });
    files.push(Generated {
        sidecar: (table_id, ImportSettings::TerrainLayers(TerrainLayersSettings::default())),
        bytes: text(sapphire_serialize::to_ron(&table).expect("a layer table writes")),
        path: table_path,
    });
    Ok(files)
}

/// One cell's tile of the test terrain: [`ground`] at each sample, rock where it's steep, sand in the valley's
/// floor, grass with soil blended over it by a pattern elsewhere, scree under the cliff; grass's density on the
/// grass; and the hole in cell (0, 0) by `(4, 4)`.
fn generate_tile(cell: CellCoord, side: u32, grid: Grid, valley: f32, cliff: f32) -> TileFile {
    let origin = [cell.x as f32 * grid.cell_size, cell.z as f32 * grid.cell_size];
    let mut tile = TileFile::filled(side, Control::default(), [255; 4], 0, [0, 0]);
    for j in 0..side {
        for i in 0..side {
            let (x, z) = (origin[0] + i as f32, origin[1] + j as f32);
            let height = ground(x, z, valley, cliff);
            let steep = (ground(x + 1.0, z, valley, cliff) - height).abs() > 1.5;
            let at = (j * side + i) as usize;
            // By the sample's place in the world, so two tiles agree on the samples they share.
            let step = side as i32 - 1;
            let world = [cell.x * step + i as i32, cell.z * step + j as i32];
            let pattern =
                (world[0].wrapping_mul(13).wrapping_add(world[1].wrapping_mul(7))).rem_euclid(64) as u32;
            let control = if steep {
                Control { base: 1, overlay: 4, blend: 96, ..Control::default() }
            } else if (x - valley).abs() < 4.0 {
                Control { base: 2, overlay: 3, blend: 64, ..Control::default() }
            } else {
                Control { base: 0, overlay: 3, blend: (pattern * 3) as u8, ..Control::default() }
            };
            let hole = cell == CellCoord { x: 0, z: 0 } && (4..7).contains(&i) && (4..6).contains(&j);
            tile.control[at] = Control { hole, ..control }.pack();
            tile.heights[at] = quantize(height);
            let grassy = control.base == 0;
            tile.cover[at] = [if grassy { 160 + (pattern as u8) } else { 0 }, 0];
            tile.tint[at] = [255, 255 - (pattern as u8) / 4, 255, 255];
        }
    }
    tile
}

/// A [`TEXTURE_SIDE`]-square RGBA PNG of `texel`.
fn png(texel: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    let image = image::RgbaImage::from_fn(TEXTURE_SIDE, TEXTURE_SIDE, |i, j| image::Rgba(texel(i, j)));
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
        .expect("a PNG encodes in memory");
    bytes
}

/// Writes `files` under `folder`, each with its sidecar.
pub fn write(folder: &Path, files: &[Generated]) -> std::io::Result<()> {
    for file in files {
        let path = folder.join(&file.path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, &file.bytes)?;
        let (id, importer) = &file.sidecar;
        let meta = sapphire_serialize::to_ron(&AssetMeta::new(*id, importer.clone()))
            .map_err(std::io::Error::other)?;
        std::fs::write(sidecar_path(&path), meta)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sources_are_known_by_their_whole_suffixes() {
        assert!(is_document_source(Path::new("ground/hills.terrain.ron")));
        assert!(is_tile_source(Path::new("ground/tiles/hills.0.-1.tile")));
        assert!(is_layers_source(Path::new("HILLS.TERRAINLAYERS.RON")));
        assert!(!is_document_source(Path::new("terrain.ron")));
        assert_eq!(
            layers_output_path(Path::new("ground/hills.terrainlayers.ron"), "sterrainlayers"),
            Path::new("ground/hills.sterrainlayers")
        );
    }

    #[test]
    fn the_hole_stays_at_the_origin_when_the_fixture_moves() {
        let cells = CellRange { min: [2, 3], max: [2, 3] };
        let files = generate("shifted", Grid { cell_size: 16.0 }, cells).unwrap();
        let file = files.iter().find(|file| file.path.ends_with(".tile")).unwrap();
        let tile = TileFile::read(&file.bytes).unwrap();
        assert!((0..16).all(|j| (0..16).all(|i| !tile.control(i, j).hole)));
    }

    #[test]
    fn the_test_terrain_is_the_same_bytes_every_run() {
        let cells = CellRange { min: [0, 0], max: [1, 1] };
        let grid = Grid { cell_size: 16.0 };
        let files = generate("hills", grid, cells).unwrap();
        assert_eq!(files, generate("hills", grid, cells).unwrap());
        let tiles: Vec<&Generated> = files.iter().filter(|file| file.path.ends_with(".tile")).collect();
        assert_eq!(tiles.len(), 4);
        let tile = TileFile::read(&tiles[0].bytes).unwrap();
        assert_eq!(tile.side, 17);
        tile.check(17, 16.0, LAYERS.len()).unwrap();
        let holes =
            (0..16).flat_map(|j| (0..16).map(move |i| (i, j))).filter(|&(i, j)| tile.control(i, j).hole);
        assert_eq!(holes.collect::<Vec<_>>(), [(4, 4), (5, 4), (6, 4), (4, 5), (5, 5), (6, 5)]);
        // Hills, a valley and a cliff: the heights span more than 10 m, and some neighbours differ by the cliff.
        let all: Vec<TileFile> = tiles.iter().map(|file| TileFile::read(&file.bytes).unwrap()).collect();
        let (low, high) = all
            .iter()
            .flat_map(|tile| tile.heights.iter())
            .fold((u16::MAX, 0), |(low, high), &h| (low.min(h), high.max(h)));
        assert!(f32::from(high - low) / 65535.0 * 64.0 > 10.0);
        let document =
            read_document(&files.iter().find(|file| file.path.ends_with(".terrain.ron")).unwrap().bytes)
                .unwrap();
        assert_eq!(document.tiles.len(), 4);
        let table =
            read_layers(&files.iter().find(|file| file.path.ends_with(".terrainlayers.ron")).unwrap().bytes)
                .unwrap();
        let grey = |_: usize, _: &TerrainLayer| Ok::<_, std::convert::Infallible>([0.5; 3]);
        assert_eq!(table.cook(Default::default(), Default::default(), grey).unwrap().low, [0, 1, 2, 3, 1]);
        assert!(table.material.is_some(), "it names its material");
        assert!(files.iter().any(|file| file.path.ends_with(".ground.material.ron")));
    }

    #[test]
    fn a_slots_textures_are_held_to_one_shape() {
        use sapphire_assets::texture::{AstcBlock, Component, Swizzle, TextureFormat};
        let files =
            generate("hills", Grid { cell_size: 16.0 }, CellRange { min: [0, 0], max: [0, 0] }).unwrap();
        let table = &files.iter().find(|file| file.path.ends_with(".terrainlayers.ron")).unwrap().bytes;
        let document = read_layers(table).unwrap();
        let desc = |width| TextureDesc {
            format: TextureFormat::Bc7RgbaUnormSrgb,
            width,
            height: 64,
            mip_level_count: 1,
            swizzle: Default::default(),
        };
        let level = vec![5; 64 * 64];
        let terrain = Some(MaterialFamily::Terrain);
        let grey = |_| Some([0.5; 3]);
        let cooked = cook_layers(table, |_| Some((desc(64), level.as_slice())), grey, |_| terrain).unwrap();
        // It holds each slot's every layer whole.
        let read = TerrainLayers::read(&cooked).unwrap();
        assert_eq!(read.albedo.layers.len(), document.layers.len());
        assert_eq!(read.normal.layers[0].as_slice(), level.as_slice());
        assert_eq!(read.references(), [document.material.unwrap()], "its material is its one dependency");
        let odd = document.layers[2].albedo;
        let error = cook_layers(
            table,
            |id| Some((desc(if id == odd { 128 } else { 64 }), level.as_slice())),
            grey,
            |_| terrain,
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("`layers[2].albedo`") && error.contains("`layers[0].albedo`"), "{error}");
        // ASTC masks of two and four channels share a block format but need different shader reads.
        let mask = Swizzle([Component::R, Component::A, Component::Zero, Component::One]);
        let mobile = |odd: Option<AssetId>| {
            cook_layers(
                table,
                |id| {
                    let desc = TextureDesc {
                        format: TextureFormat::Astc { block: AstcBlock::B4x4, srgb: false },
                        swizzle: if Some(id) == odd { Swizzle::IDENTITY } else { mask },
                        ..desc(64)
                    };
                    Some((desc, level.as_slice()))
                },
                grey,
                |_| terrain,
            )
        };
        mobile(None).expect("same mapping");
        let error = mobile(Some(document.layers[1].normal)).unwrap_err().to_string();
        for detail in ["layers[1].normal", "layers[0].normal", "ra01", "rgba"] {
            assert!(error.contains(detail), "{error}");
        }
        let missing = document.layers[1].normal;
        let error =
            cook_layers(table, |id| (id != missing).then(|| (desc(64), level.as_slice())), grey, |_| terrain)
                .unwrap_err()
                .to_string();
        assert!(error.contains("`layers[1].normal`"), "{error}");
        // Its material is the terrain family's.
        let error = cook_layers(
            table,
            |_| Some((desc(64), level.as_slice())),
            grey,
            |_| Some(MaterialFamily::Environment),
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("`material`") && error.contains("environment"), "{error}");
        let error = cook_layers(table, |_| Some((desc(64), level.as_slice())), grey, |_| None)
            .unwrap_err()
            .to_string();
        assert!(error.contains("no material"), "{error}");
        // Each layer carries its albedo's mean as the cook took it (M6 G4d), and one without a source is refused.
        let shade = |id: AssetId| Some([0.1, 0.2, f32::from(id.to_bytes()[0]) / 255.0]);
        let cooked = cook_layers(table, |_| Some((desc(64), level.as_slice())), shade, |_| terrain).unwrap();
        let read = TerrainLayers::read(&cooked).unwrap();
        for (layer, authored) in read.layers.iter().zip(&document.layers) {
            assert_eq!(layer.mean.map(|channel| channel.to_native()), shade(authored.albedo).unwrap());
        }
        let sourceless = document.layers[3].albedo;
        let error = cook_layers(
            table,
            |_| Some((desc(64), level.as_slice())),
            |id| (id != sourceless).then_some([0.5; 3]),
            |_| terrain,
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("`layers[3].albedo`") && error.contains("no source image"), "{error}");
    }

    /// An albedo's mean is the linear mean of its source's pixels (M6 G4d): a PNG's sRGB bytes decoded before the
    /// average, never averaged and then decoded.
    #[test]
    fn an_albedos_mean_is_its_sources_linear_mean() {
        use crate::texture::import;
        // Two pixels: sRGB (255, 188, 0) and (0, 188, 64), so red 1.0 and 0.0, green 188 twice, blue 0 and 64.
        let mut png = Vec::new();
        image::RgbaImage::from_raw(2, 1, vec![255, 188, 0, 255, 0, 188, 64, 255])
            .unwrap()
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let settings = TextureSettings::from(TextureClass::Color(Default::default()));
        let source = import(Path::new("ground.png"), &png, &settings).unwrap();
        let mean = albedo_mean(&source);
        let linear = |byte: u8| crate::color::srgb_to_linear(f32::from(byte) / 255.0);
        let expected = [0.5, linear(188), linear(64) / 2.0];
        for (found, expected) in mean.iter().zip(expected) {
            assert!((found - expected).abs() < 1e-6, "{mean:?} against {expected}");
        }
        // Not the sRGB bytes' mean decoded afterwards: (255 + 0) / 2 is 0.214 linear, not 0.5.
        assert!((mean[0] - linear(128)).abs() > 0.2);
    }
}
