//! Terrain (M6 W12a): a height field over a zone's cells, its documents, its tiles and what a cook makes of
//! them, in both halves of the zone.
//!
//! # The documents
//!
//! - **`<name>.terrain.ron`** ([`TerrainDocument`], `sapphire::zone::TerrainDocument` version 1, unknown fields
//!   refused, a `.meta` identity): the sample spacing ([`SPACING`], 1 m), the height range a tile's 16-bit
//!   heights map to, its layer table by its sidecar's ID, the rectangle of the zone's cells it covers, and a
//!   binary tile for each of those cells by its sidecar's ID. A zone names it by `terrain`.
//! - **A tile**, `<name>.<x>.<z>.tile` by convention (any name ending `.tile`, each with its own `.meta`): the
//!   flat file [`tile`] describes, one a cell, its channels planar so a region of it is a set of byte ranges. An
//!   editor writes new ones and strokes them by [`edit`] (M6 W14).
//! - **`<name>.terrainlayers.ron`** ([`TerrainLayersDocument`], version 1): at most [`MAX_LAYERS`] layers, each
//!   naming its albedo and normal textures by ID, its tiling and, past the fourth, the layer Mobile-Low draws in
//!   its place; and (M6 W13b) the terrain material the ground draws with, by ID (`material`, optional: none
//!   draws with the family's defaults). It cooks to [`TerrainLayers`] (`.sterrainlayers`), which holds each
//!   slot's textures whole, every level, held to one size and format a slot ([`LayerTextures`]), since the
//!   renderer copies them into one array a slot; its only dependency is the material.
//!
//! # Seams
//!
//! A tile is `cell_size / spacing + 1` samples a side, so neighbours share their edge samples: a tile's +X
//! column is the same ground as the next tile's −X column. Every cook holds the two equal in height
//! ([`check_seams`]), so no crack can open at a cell's edge on any cook. A zone with terrain has cells a whole
//! number of 2 m steps across, since the mobile cook keeps every second sample ([`halve`]): every edge sample
//! a phone keeps is one the desktop keeps too, so the seams agree there as well.
//!
//! # The diagonal
//!
//! A square between four samples is two triangles, and every square of every terrain is cut the same way
//! ([`SQUARE_TRIANGLES`]): along the diagonal from its −X −Z sample to its +X +Z sample, each triangle
//! counter-clockwise seen from above. Everything that makes triangles of a field cuts by this rule (the
//! collision world's height field, M6 W12b; the nav bake, W12c; the drawn patches, W13), so a body stands, a
//! path runs and the ground draws on one surface.
//!
//! # What a cook makes
//!
//! - **The simulation's half** ([`CookedTerrainField`], inline in the `.szone`): every cell's heights at the
//!   source spacing and its holes, a bit a square, the same values from the desktop and the mobile cook, so a
//!   replay's digest never differs by platform. Inline rather than a sub-asset: the simulation loads it before
//!   its first step and keeps it, as it does the zone, so an asset of its own would only add a kind and a
//!   handle; and the digest hashes its values in the zone's own section ("terrain", written only for a zone
//!   with terrain, so every other zone keeps its digest). W12b's height field reads it.
//! - **The presentation's half** ([`CookedZoneTerrain`]): the layer table and a [`TerrainTile`] a cell, a
//!   sub-asset of the zone (`town.terrain.2.-1.sterrain`), at 1 m on the desktop cook and 2 m on the mobile
//!   cook, with every channel. What W13 draws and grass and scatter read.
//!
//! # Sizes
//!
//! A sample is 12 bytes in a tile (heights 2, control 4, tint 4, cover 2), so a 64 m cell's channels are
//! 65² × 12 = 50,700 bytes at 1 m (50,764 in its source file, with the 64-byte header) and 33² × 12 = 13,068 at
//! 2 m, each cooked tile a little more for its archive; its share of the simulation's half is 65² × 2 + 4,096 / 8
//! = 8,962 bytes. The cook holds a zone's simulation half to 8 MiB, half the phones' zones pool, so the
//! largest zone with terrain is about 930 such cells (near 2 km square): about 45 MiB of desktop tiles,
//! 12 MiB of mobile ones, and 8 MiB of field in its `.szone` on both.
//!
//! Everything here is plain data and integer arithmetic: a cook makes it the same bytes on every machine.

pub mod edit;
pub mod tile;

use bevy_reflect::{Reflect, TypePath};
use sapphire_reflect::Versioned;
use sapphire_serialize::AssetId;
use sapphire_serialize::cooked::AlignedVec;
use serde::{Deserialize, Serialize};

pub use self::tile::{
    ArchivedTerrainTile, Control, HEADER_LEN, MOBILE_STEP, TERRAIN_TILE_EXTENSION, TerrainTile, TileError,
    TileFile, halve,
};
use crate::document::{ZoneError, check_names};
use crate::grid::{CellCoord, Grid, MAX_COORDINATE};

/// The sample spacing of every source tile and of the desktop cook, in metres (spec §3.4).
pub const SPACING: f32 = 1.0;

/// What a terrain document's source's file name ends with.
pub const TERRAIN_SUFFIX: &str = ".terrain.ron";

/// What a layer table's source's file name ends with.
pub const LAYERS_SUFFIX: &str = ".terrainlayers.ron";

/// Conventional file extension for a cooked layer table.
pub const TERRAIN_LAYERS_EXTENSION: &str = "sterrainlayers";

/// The most layers a table may hold: three bits of the control map's each.
pub const MAX_LAYERS: usize = 8;

/// How many of a table's layers Mobile-Low draws: the first four, each later layer by its stand-in.
pub const MOBILE_LOW_LAYERS: usize = 4;

/// The most cells a terrain may name, a bound of the format: 256 a side, 4 km of 16 m cells. The cook's
/// budget binds far sooner, at about 930 cells of 64 m.
pub const MAX_TILES: usize = 1 << 16;

/// The longest a layer's texture may repeat over, in metres.
pub const MAX_TILING: f32 = 1024.0;

/// A terrain document (see the [module docs](self)).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct TerrainDocument {
    /// Between neighbouring samples, in metres: [`SPACING`].
    pub spacing: f32,
    /// What a tile's heights map to: 0 is `min` and 65,535 `max`, in metres.
    pub heights: HeightRange,
    /// Its layer table, a `.terrainlayers.ron` source, by its sidecar's ID.
    pub layers: AssetId,
    /// The rectangle of the zone's cells it covers, corners included.
    pub cells: CellRange,
    /// A tile for each of those cells, each once.
    pub tiles: Vec<TerrainTileEntry>,
}

impl Versioned for TerrainDocument {
    /// 1: M6 W12a.
    const VERSION: u32 = 1;
}

/// The heights a tile's 16 bits span, in metres.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct HeightRange {
    pub min: f32,
    pub max: f32,
}

impl HeightRange {
    fn check(self) -> Result<(), ZoneError> {
        let HeightRange { min, max } = self;
        let real = |value: f32| value.is_finite() && value.abs() <= MAX_COORDINATE;
        if !real(min) || !real(max) {
            let problem = format!("{min} to {max} m isn't finite and within {MAX_COORDINATE} m");
            return Err(ZoneError::invalid("heights", problem));
        }
        if max <= min {
            return Err(ZoneError::invalid("heights", format!("{min} to {max} m is empty")));
        }
        Ok(())
    }
}

/// Cells from `min` to `max`, each `(x, z)`, both included.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct CellRange {
    pub min: [i32; 2],
    pub max: [i32; 2],
}

/// One cell's tile.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct TerrainTileEntry {
    /// `(x, z)`, in the zone's grid.
    pub cell: [i32; 2],
    /// A `.tile` source, by its sidecar's ID.
    pub tile: AssetId,
    /// A mesh the zone places that draws this cell's ground where its terrain doesn't (M6 W13a): placed undrawn
    /// while the terrain draws, drawn when it doesn't. The benchmark's nature zone names its cell meshes, which its
    /// probe grid bakes against and the terrain is measured against; a zone built on terrain names none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stand_in: Option<AssetId>,
}

impl CellRange {
    /// How many cells it holds, if it's a rectangle at all.
    fn count(self) -> Option<usize> {
        let [x0, z0] = self.min;
        let [x1, z1] = self.max;
        if x1 < x0 || z1 < z0 {
            return None;
        }
        let width = usize::try_from(i64::from(x1) - i64::from(x0) + 1).ok()?;
        let depth = usize::try_from(i64::from(z1) - i64::from(z0) + 1).ok()?;
        width.checked_mul(depth)
    }

    /// Whether `cell` is in it.
    #[must_use]
    pub fn holds(self, cell: [i32; 2]) -> bool {
        (self.min[0]..=self.max[0]).contains(&cell[0]) && (self.min[1]..=self.max[1]).contains(&cell[1])
    }

    /// Its cells, by ascending `[x, z]`.
    pub fn iter(self) -> impl Iterator<Item = CellCoord> {
        (self.min[0]..=self.max[0])
            .flat_map(move |x| (self.min[1]..=self.max[1]).map(move |z| CellCoord { x, z }))
    }
}

impl TerrainDocument {
    /// Reads a document from RON text and checks it.
    pub fn from_ron(text: &str) -> Result<Self, ZoneError> {
        let document: Self = sapphire_serialize::from_ron(text).map_err(Box::new)?;
        document.check()?;
        Ok(document)
    }

    /// Checks everything that needs nothing outside the document, naming the field: the spacing, a height range
    /// that's real, a rectangle of cells within [`MAX_TILES`], and a tile for each of its cells, once, each tile
    /// named once. Whether each tile is a tile and the right size is the cook's to say.
    pub fn check(&self) -> Result<(), ZoneError> {
        self.check_entries()?;
        if let Some(cell) = self.cells_without_tiles().first() {
            let problem = format!("cell ({}, {}) has no tile", cell.x, cell.z);
            return Err(ZoneError::invalid("tiles", problem));
        }
        Ok(())
    }

    /// [`Self::check`] but that every cell has a tile (M6 W14): what an editor holds a terrain to while its tiles
    /// are still to write ([`edit::new_tile`]), each cell without one an issue rather than a refusal.
    pub fn check_entries(&self) -> Result<(), ZoneError> {
        if self.spacing != SPACING {
            let problem = format!("{} m isn't the {SPACING} m every terrain is sampled at", self.spacing);
            return Err(ZoneError::invalid("spacing", problem));
        }
        self.heights.check()?;
        let cells = self.cells;
        let count = cells.count().ok_or_else(|| {
            ZoneError::invalid(
                "cells",
                format!("{:?} to {:?} isn't a rectangle of cells", cells.min, cells.max),
            )
        })?;
        if count > MAX_TILES {
            let problem = format!("{count} cells is more than the {MAX_TILES} a terrain may cover");
            return Err(ZoneError::invalid("cells", problem));
        }
        let mut seen = std::collections::BTreeMap::new();
        let mut tiles = std::collections::BTreeMap::new();
        for (index, entry) in self.tiles.iter().enumerate() {
            let field = format!("tiles[{index}]");
            if !cells.holds(entry.cell) {
                let problem = format!(
                    "{:?} is outside the terrain's cells, {:?} to {:?}",
                    entry.cell, cells.min, cells.max
                );
                return Err(ZoneError::invalid(format!("{field}.cell"), problem));
            }
            if let Some(first) = seen.insert(entry.cell, index) {
                let problem = format!("{:?} is tiles[{first}]'s cell too", entry.cell);
                return Err(ZoneError::invalid(format!("{field}.cell"), problem));
            }
            if let Some(first) = tiles.insert(entry.tile, index) {
                let problem = format!("{} is tiles[{first}]'s tile too", entry.tile);
                return Err(ZoneError::invalid(format!("{field}.tile"), problem));
            }
        }
        Ok(())
    }

    /// Its cells that no entry of `tiles` names, by ascending `[x, z]`: none for cells that aren't a rectangle
    /// within [`MAX_TILES`], which [`Self::check_entries`] refuses.
    #[must_use]
    pub fn cells_without_tiles(&self) -> Vec<CellCoord> {
        if self.cells.count().is_none_or(|count| count > MAX_TILES) {
            return Vec::new();
        }
        let named: std::collections::BTreeSet<[i32; 2]> = self.tiles.iter().map(|entry| entry.cell).collect();
        self.cells.iter().filter(|cell| !named.contains(&[cell.x, cell.z])).collect()
    }

    /// Checks it against the zone's grid, naming the field: its cells within [`MAX_COORDINATE`] of the origin.
    /// Checks the cell size with [`tile_side`] before measuring reach. Returns a tile's side in samples.
    pub fn check_grid(&self, grid: Grid) -> Result<u32, ZoneError> {
        let side = tile_side(grid).map_err(|problem| ZoneError::invalid("grid.cell_size", problem))?;
        // In f64, so a cell at `i32::MAX` reaches past the limit rather than overflowing to its far edge.
        let reach = |cell: f64| cell * f64::from(grid.cell_size);
        let [x0, z0] = self.cells.min.map(f64::from);
        let [x1, z1] = self.cells.max.map(f64::from);
        let limit = f64::from(MAX_COORDINATE);
        if reach(x0) < -limit || reach(z0) < -limit || reach(x1 + 1.0) > limit || reach(z1 + 1.0) > limit {
            let problem = format!("they reach past {MAX_COORDINATE} m of {} m cells", grid.cell_size);
            return Err(ZoneError::invalid("cells", problem));
        }
        Ok(side)
    }

    /// Each cell's tile, by ascending `[x, z]`.
    #[must_use]
    pub fn tiles_by_cell(&self) -> Vec<(CellCoord, AssetId)> {
        let mut tiles: Vec<(CellCoord, AssetId)> = self
            .tiles
            .iter()
            .map(|entry| (CellCoord { x: entry.cell[0], z: entry.cell[1] }, entry.tile))
            .collect();
        tiles.sort_unstable_by_key(|(cell, _)| *cell);
        tiles
    }
}

/// A source tile's side in samples on `grid` is `cell_size / SPACING + 1`. The cell size must lie between
/// [`crate::grid::MIN_CELL_SIZE`] and [`crate::grid::MAX_CELL_SIZE`] inclusive and span a whole number of
/// 2 m steps (the mobile cook keeps every second sample).
pub fn tile_side(grid: Grid) -> Result<u32, String> {
    grid.check()?;
    let steps = grid.cell_size / (SPACING * MOBILE_STEP as f32);
    if steps.fract() != 0.0 || steps < 1.0 {
        return Err(format!(
            "a zone with terrain has cells a whole number of {} m steps across, and {} m isn't",
            SPACING * MOBILE_STEP as f32,
            grid.cell_size
        ));
    }
    Ok(steps as u32 * MOBILE_STEP + 1)
}

/// A terrain's layer table (see the [module docs](self)).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct TerrainLayersDocument {
    /// By the index a tile's control map names, at most [`MAX_LAYERS`].
    pub layers: Vec<TerrainLayer>,
    /// The terrain family's material its ground draws with, by its sidecar's ID (M6 W13b,
    /// `sapphire_assets::material::TerrainMaterial`): each layer's colour and height, the blend, the slope rule and
    /// the light. None draws with the family's defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<AssetId>,
}

impl Versioned for TerrainLayersDocument {
    /// 1: M6 W12a; its material (M6 W13b), optional, so a table naming none reads as it was. (W13a's plain
    /// colour a layer moved to the material before either landed.) A layer's `low_color` (line 47's review) is
    /// optional too.
    const VERSION: u32 = 1;
}

/// One layer of ground: what a control map's base or overlay names.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct TerrainLayer {
    /// Unique among the table's layers.
    pub name: String,
    /// Its colour, a texture source by its sidecar's ID: every layer's of one size and format.
    pub albedo: AssetId,
    /// Its normal map, likewise.
    pub normal: AssetId,
    /// How far one repeat of its textures reaches over the ground, in metres.
    pub tiling: f32,
    /// What Mobile-Low draws in its place, one of the first [`MOBILE_LOW_LAYERS`] by index: needed past them,
    /// and refused on them, which Mobile-Low draws as they are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub low: Option<u8>,
    /// The colour Mobile-Low multiplies its stand-in's texture by where it draws this layer (line 47's review), linear
    /// RGB: this layer's mean albedo over its stand-in's, so a forest floor drawn as the meadow stays olive. Only past
    /// the first [`MOBILE_LOW_LAYERS`], each channel above 0 and at most [`MAX_LOW_COLOR`]; none keeps the stand-in's
    /// own colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub low_color: Option<[f32; 3]>,
}

/// Whether `color` is a [`CookedTerrainLayer::mean`]: each channel from 0 to 1.
fn is_mean(color: [f32; 3]) -> bool {
    color.iter().all(|channel| (0.0..=1.0).contains(channel))
}

/// The most a [`TerrainLayer::low_color`] channel multiplies its stand-in's colour by.
pub const MAX_LOW_COLOR: f32 = 8.0;

/// Whether `color` is a [`TerrainLayer::low_color`]: each channel above 0 and at most [`MAX_LOW_COLOR`].
fn is_low_color(color: [f32; 3]) -> bool {
    color.iter().all(|channel| channel.is_finite() && *channel > 0.0 && *channel <= MAX_LOW_COLOR)
}

impl TerrainLayersDocument {
    /// Reads a document from RON text and checks it.
    pub fn from_ron(text: &str) -> Result<Self, ZoneError> {
        let document: Self = sapphire_serialize::from_ron(text).map_err(Box::new)?;
        document.check()?;
        Ok(document)
    }

    /// Checks everything that needs nothing outside the document, naming the field. Whether each texture is a
    /// texture, and of its slot's size and format, is the cook's to say.
    pub fn check(&self) -> Result<(), ZoneError> {
        let count = self.layers.len();
        if !(1..=MAX_LAYERS).contains(&count) {
            let problem = format!("{count} layers isn't from 1 to the {MAX_LAYERS} a table may hold");
            return Err(ZoneError::invalid("layers", problem));
        }
        check_names("layers", self.layers.iter().map(|layer| layer.name.as_str()))?;
        for (index, layer) in self.layers.iter().enumerate() {
            let field = |name: &str| format!("layers[{index}].{name}");
            if !(layer.tiling.is_finite() && layer.tiling > 0.0 && layer.tiling <= MAX_TILING) {
                let problem = format!("{} m isn't from above 0 to {MAX_TILING} m", layer.tiling);
                return Err(ZoneError::invalid(field("tiling"), problem));
            }
            match (index < MOBILE_LOW_LAYERS, layer.low_color) {
                (true, Some(_)) => {
                    let problem =
                        format!("Mobile-Low draws the first {MOBILE_LOW_LAYERS} layers as they are");
                    return Err(ZoneError::invalid(field("low_color"), problem));
                }
                (false, Some(color)) if !is_low_color(color) => {
                    let problem =
                        format!("{color:?} isn't above 0 and at most {MAX_LOW_COLOR} in each channel");
                    return Err(ZoneError::invalid(field("low_color"), problem));
                }
                _ => {}
            }
            match (index < MOBILE_LOW_LAYERS, layer.low) {
                (true, None) => {}
                (true, Some(_)) => {
                    let problem =
                        format!("Mobile-Low draws the first {MOBILE_LOW_LAYERS} layers as they are");
                    return Err(ZoneError::invalid(field("low"), problem));
                }
                (false, None) => {
                    let problem = format!(
                        "Mobile-Low draws {MOBILE_LOW_LAYERS} layers, so a later one names which of them it draws in its place"
                    );
                    return Err(ZoneError::invalid(field("low"), problem));
                }
                (false, Some(low)) if usize::from(low) >= MOBILE_LOW_LAYERS => {
                    let problem = format!("{low} isn't one of the first {MOBILE_LOW_LAYERS} layers");
                    return Err(ZoneError::invalid(field("low"), problem));
                }
                (false, Some(_)) => {}
            }
        }
        Ok(())
    }

    /// The cooked table, with each slot's textures as the cook made them, every layer's whole
    /// ([`TerrainLayers::albedo`]), and each layer's albedo's mean as `mean` takes it from the albedo's source, by
    /// the layer's index and the layer (M6 G4d: nobody authors it, so no table can lack it).
    ///
    /// # Errors
    ///
    /// The first error `mean` returns: the cook takes every layer's mean or refuses the table.
    pub fn cook<E>(
        &self,
        albedo: LayerTextures,
        normal: LayerTextures,
        mut mean: impl FnMut(usize, &TerrainLayer) -> Result<[f32; 3], E>,
    ) -> Result<TerrainLayers, E> {
        let layers = (self.layers.iter().enumerate())
            .map(|(index, layer)| {
                Ok(CookedTerrainLayer {
                    name: layer.name.clone(),
                    albedo: layer.albedo,
                    normal: layer.normal,
                    tiling: layer.tiling,
                    low_color: layer.low_color.unwrap_or([1.0; 3]),
                    mean: mean(index, layer)?,
                })
            })
            .collect::<Result<_, E>>()?;
        Ok(TerrainLayers {
            albedo,
            normal,
            layers,
            low: (self.layers.iter().enumerate())
                .map(|(index, layer)| layer.low.unwrap_or(index as u8))
                .collect(),
            material: self.material,
        })
    }
}

/// A terrain's layer table, cooked (`.sterrainlayers`): an rkyv archive read in place. It holds its layers'
/// textures whole, every level of each, as the renderer copies them into one array a slot (M6 W13b): fixed in
/// size per cook and never streamed, so the server loads no texture of it and the streamer never meets them. Its
/// material is its one dependency.
#[derive(Clone, Debug, PartialEq, TypePath, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
#[type_path = "sapphire::zone"]
pub struct TerrainLayers {
    /// By the index a control map names.
    pub layers: Vec<CookedTerrainLayer>,
    /// Mobile-Low's layer for each of [`Self::layers`]: itself for the first [`MOBILE_LOW_LAYERS`], its stand-in
    /// past them. W13 remaps a control map's indices through it on that tier, so no tile changes.
    pub low: Vec<u8>,
    /// The terrain material its ground draws with ([`TerrainLayersDocument::material`]), a dependency.
    pub material: Option<AssetId>,
    /// Every layer's albedo, whole, in the layers' order.
    pub albedo: LayerTextures,
    /// Every layer's normal map, likewise.
    pub normal: LayerTextures,
}

impl Versioned for TerrainLayers {
    /// 1: M6 W12a. 2: each layer's plain colour (M6 W13a). 3: the colour gone to its material, which it names, and
    /// its textures held whole (M6 W13b). 4: each layer's stand-in colour (line 47's review). 5: each layer's
    /// albedo's mean (M6 G4d).
    const VERSION: u32 = 5;
}

/// One slot's textures of a table (its albedos or its normal maps), every layer's of one shape, as the cook made
/// them (`sapphire_assets::texture`'s levels): the format by its `VkFormat` value, level 0's size, the levels, the
/// swizzle, and each layer's levels from the largest, tightly packed, one after another.
#[derive(Clone, Debug, Default, PartialEq, Eq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct LayerTextures {
    pub format: u32,
    pub width: u32,
    pub height: u32,
    pub levels: u32,
    /// KTX2's `KTXswizzle`, four of `rgba01`.
    pub swizzle: [u8; 4],
    pub layers: Vec<Vec<u8>>,
}

/// One layer, cooked.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedTerrainLayer {
    pub name: String,
    pub albedo: AssetId,
    pub normal: AssetId,
    /// Metres a repeat.
    pub tiling: f32,
    /// What Mobile-Low multiplies its stand-in's colour by where it draws this layer
    /// ([`TerrainLayer::low_color`]): white for the first [`MOBILE_LOW_LAYERS`] and a layer naming none.
    pub low_color: [f32; 3],
    /// Its albedo's mean colour, linear RGB, each channel from 0 to 1 (M6 G4d): what the grass ring's edge takes of
    /// this layer's ground, a chunk of grass at a time, on the CPU, which can't read the cooked texture. The cook
    /// takes it from the albedo's source before compression; it is never authored.
    pub mean: [f32; 3],
}

impl TerrainLayers {
    pub fn to_cooked(&self) -> Result<AlignedVec, ZoneError> {
        Ok(sapphire_serialize::to_cooked(self)?)
    }

    /// Reads cooked bytes in place, checking the envelope, the archive and every value a reader leans on.
    pub fn read(bytes: &[u8]) -> Result<&ArchivedTerrainLayers, ZoneError> {
        let layers = sapphire_serialize::access::<Self>(bytes)?;
        layers.validate()?;
        Ok(layers)
    }
}

impl ArchivedTerrainLayers {
    /// Checks what a reader leans on: 1 to [`MAX_LAYERS`] layers, each named and tiled as a document's check
    /// allows, and a Mobile-Low layer for each, itself among the first four and one of them past.
    pub fn validate(&self) -> Result<(), ZoneError> {
        let invalid = |problem: String| ZoneError::invalid("terrain layers", problem);
        let count = self.layers.len();
        if !(1..=MAX_LAYERS).contains(&count) || self.low.len() != count {
            return Err(invalid(format!("{count} layers and {} for Mobile-Low", self.low.len())));
        }
        for (slot, textures) in [("albedo", &self.albedo), ("normal", &self.normal)] {
            let (width, height) = (textures.width.to_native(), textures.height.to_native());
            let levels = textures.levels.to_native();
            let real = (1..=16384).contains(&width)
                && (1..=16384).contains(&height)
                && (1..=width.max(height).ilog2() + 1).contains(&levels);
            if !real || textures.layers.len() != count {
                return Err(invalid(format!(
                    "its {slot} textures are {} of {width}×{height} with {levels} levels, for {count} layers",
                    textures.layers.len()
                )));
            }
            let first = textures.layers[0].len();
            if first == 0 || textures.layers.iter().any(|layer| layer.len() != first) {
                return Err(invalid(format!("its {slot} textures aren't of one size")));
            }
        }
        check_names("layers", self.layers.iter().map(|layer| layer.name.as_str()))?;
        for (index, (layer, &low)) in self.layers.iter().zip(self.low.iter()).enumerate() {
            let tiling = layer.tiling.to_native();
            if !(tiling.is_finite() && tiling > 0.0 && tiling <= MAX_TILING) {
                return Err(invalid(format!("layer {index} tiles every {tiling} m")));
            }
            let low = usize::from(low);
            let good = if index < MOBILE_LOW_LAYERS { low == index } else { low < MOBILE_LOW_LAYERS };
            if !good {
                return Err(invalid(format!("layer {index} stands in for layer {low} on Mobile-Low")));
            }
            let color = layer.low_color.map(|channel| channel.to_native());
            if !is_low_color(color) || (index < MOBILE_LOW_LAYERS && color != [1.0; 3]) {
                return Err(invalid(format!("layer {index}'s stand-in colour is {color:?}")));
            }
            let mean = layer.mean.map(|channel| channel.to_native());
            if !is_mean(mean) {
                return Err(invalid(format!("layer {index}'s mean colour is {mean:?}")));
            }
        }
        Ok(())
    }

    /// What it depends on: its material, if it names one. Its textures it holds.
    #[must_use]
    pub fn references(&self) -> Vec<AssetId> {
        self.material.as_ref().copied().into_iter().collect()
    }
}

/// The simulation's terrain (see the [module docs](self#what-a-cook-makes)): every cell's heights at the source
/// spacing, and its holes.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedTerrainField {
    /// Between samples, in metres: [`SPACING`].
    pub spacing: f32,
    /// A cell's samples a side: its `cell_size / spacing + 1`.
    pub side: u32,
    /// What a height of 0 is, in metres.
    pub height_min: f32,
    /// What a height of 65,535 is, in metres.
    pub height_max: f32,
    /// Each of the terrain's cells once, by ascending `[x, z]`.
    pub cells: Vec<CookedFieldCell>,
}

/// One cell of the simulation's terrain.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedFieldCell {
    /// `[x, z]`.
    pub coord: [i32; 2],
    /// `side × side`, row after row along +Z, each row along +X from the cell's −X, −Z corner.
    pub heights: Vec<u16>,
    /// A bit a square between four samples, `(side − 1)²` of them in the heights' order, by the square's −X, −Z
    /// sample: bit `q % 32` of word `q / 32`, set where the ground has a hole. Spare bits are clear.
    pub holes: Vec<u32>,
}

impl CookedTerrainField {
    /// The field of a terrain's source `tiles`, each `side` samples a side, by ascending cell, over `heights`:
    /// every cell's heights whole and its holes ([`field_cell`]). What the zone's cook writes into its
    /// simulation half, and what a zone built in code makes of the same tiles (M6 W13a), so the two are the same
    /// bytes. Seams and each tile's checks are the caller's ([`check_seams`], [`TileFile::check`]).
    #[must_use]
    pub fn of_tiles<'a>(
        side: u32,
        heights: HeightRange,
        tiles: impl IntoIterator<Item = (CellCoord, &'a TileFile)>,
    ) -> Self {
        Self {
            spacing: SPACING,
            side,
            height_min: heights.min,
            height_max: heights.max,
            cells: tiles.into_iter().map(|(cell, tile)| field_cell(cell, tile)).collect(),
        }
    }

    /// The ground its cells cover, `(x, z)` from and to, in metres: none with no cells.
    #[must_use]
    pub fn bounds(&self) -> Option<([f32; 2], [f32; 2])> {
        let size = self.side.saturating_sub(1) as f32 * self.spacing;
        let first = self.cells.first()?;
        let mut low = first.coord;
        let mut high = first.coord;
        for cell in &self.cells {
            low = [low[0].min(cell.coord[0]), low[1].min(cell.coord[1])];
            high = [high[0].max(cell.coord[0]), high[1].max(cell.coord[1])];
        }
        Some((low.map(|at| at as f32 * size), high.map(|at| (at + 1) as f32 * size)))
    }

    /// The ground's height at world `(x, z)` in metres, on the triangle of its square that holds it
    /// ([`SQUARE_TRIANGLES`], a cell's −X −Z corner at its coordinate times its size, as the collision world
    /// stands it), its corners by [`metres`]; `None` over a hole or off the terrain. The cook's navmesh checks
    /// read a ground polygon's height here (M6 W12c); the simulation reads the same bits from its collision
    /// world's fields (`sapphire_gameplay::TerrainHeights`). It reaches the
    /// simulation's checksum, and every machine answers the same: corners by [`metres`] (`f64`, narrowed once),
    /// then plain `f32` `+ - * /`, `floor` and `clamp`, each IEEE-exact, with no fused multiply-add (Rust never
    /// contracts one on its own); `floor` may be the C library's `floorf` (x86-64's baseline has no
    /// rounding instruction), which is exact in every library.
    #[must_use]
    pub fn height_at(&self, x: f32, z: f32) -> Option<f32> {
        let shape =
            FieldShape { side: self.side, spacing: self.spacing, min: self.height_min, max: self.height_max };
        shape.height_at(x, z, |coord| {
            let key = [coord.x, coord.z];
            self.cells.binary_search_by_key(&key, |cell| cell.coord).ok().map(|index| &self.cells[index])
        })
    }
}

/// What [`FieldShape::height_at`] reads of a cell, owned or archived.
trait FieldCellRead {
    fn height(&self, index: usize) -> u16;
    fn hole(&self, side: u32, i: u32, j: u32) -> bool;
}

impl FieldCellRead for CookedFieldCell {
    fn height(&self, index: usize) -> u16 {
        self.heights[index]
    }

    fn hole(&self, side: u32, i: u32, j: u32) -> bool {
        let square = (j * (side - 1) + i) as usize;
        self.holes[square / 32] >> (square % 32) & 1 == 1
    }
}

impl FieldCellRead for ArchivedCookedFieldCell {
    fn height(&self, index: usize) -> u16 {
        self.heights[index].to_native()
    }

    fn hole(&self, side: u32, i: u32, j: u32) -> bool {
        self.is_hole(side, i, j)
    }
}

/// A field's samples a side, spacing and range, for [`CookedTerrainField::height_at`].
struct FieldShape {
    side: u32,
    spacing: f32,
    min: f32,
    max: f32,
}

impl FieldShape {
    fn height_at<'a, C: FieldCellRead + 'a>(
        &self,
        x: f32,
        z: f32,
        cell_at: impl Fn(CellCoord) -> Option<&'a C>,
    ) -> Option<f32> {
        let (side, spacing) = (self.side, self.spacing);
        let size = (side - 1) as f32 * spacing;
        let (cx, cz) = ((x / size).floor(), (z / size).floor());
        let fits = |value: f32| value.is_finite() && value >= i32::MIN as f32 && value < i32::MAX as f32;
        if !(fits(cx) && fits(cz)) {
            return None;
        }
        let cell = cell_at(CellCoord { x: cx as i32, z: cz as i32 })?;
        // Where in the cell, in squares: the far edge belongs to the last square.
        let along = |at: f32, corner: f32| ((at - corner * size) / spacing).clamp(0.0, (side - 1) as f32);
        let (u, v) = (along(x, cx), along(z, cz));
        let (i, j) = ((u.floor() as u32).min(side - 2), (v.floor() as u32).min(side - 2));
        if cell.hole(side, i, j) {
            return None;
        }
        let (u, v) = (u - i as f32, v - j as f32);
        let height =
            |di: u32, dj: u32| metres(cell.height(((j + dj) * side + i + di) as usize), self.min, self.max);
        // The diagonal runs from (0, 0) to (1, 1): the first triangle holds v >= u, the second u >= v.
        let (h00, h11) = (height(0, 0), height(1, 1));
        Some(if v >= u {
            h00 + v * (height(0, 1) - h00) + u * (h11 - height(0, 1))
        } else {
            h00 + u * (height(1, 0) - h00) + v * (h11 - height(1, 0))
        })
    }
}

/// A square's two triangles (see "The diagonal" in the [module docs](self#the-diagonal)), each by its corners as
/// `[di, dj]` from the square's −X −Z sample `(i, j)`: the diagonal runs from `[0, 0]` to `[1, 1]`, and each
/// triangle is counter-clockwise seen from above, so its normal points up. A square with its hole bit set has
/// neither.
pub const SQUARE_TRIANGLES: [[[u32; 2]; 3]; 2] = [[[0, 0], [0, 1], [1, 1]], [[0, 0], [1, 1], [1, 0]]];

/// How many words a cell of `side` samples holds its holes in.
#[must_use]
pub fn hole_words(side: u32) -> usize {
    let squares = (side as usize - 1) * (side as usize - 1);
    squares.div_ceil(32)
}

/// A height's metres over `min` to `max`: `min + value × (max − min) / 65,535`, worked in `f64` (each step
/// exact or one correctly rounded operation) and narrowed once, so every machine reads the same, 0 is `min`
/// exactly and 65,535 is `max` exactly. A step is `(max − min) / 65,535`: about 1 mm over a 64 m range, 1.5 cm
/// over 1 km, and 0.5 m over the widest range a document may name (±16,384 m).
#[must_use]
pub fn metres(value: u16, min: f32, max: f32) -> f32 {
    let (min, max) = (f64::from(min), f64::from(max));
    (min + f64::from(value) * (max - min) / f64::from(u16::MAX)) as f32
}

impl ArchivedCookedTerrainField {
    /// The cell at `coord`, if the terrain covers it.
    #[must_use]
    pub fn cell(&self, coord: CellCoord) -> Option<&ArchivedCookedFieldCell> {
        let key = [coord.x, coord.z];
        let index = self.cells.binary_search_by_key(&key, |cell| cell.coord()).ok()?;
        self.cells.get(index)
    }

    /// The field as a cook wrote it, for a tool that keeps it past the bytes it was read from (the editor's wall
    /// strokes, M6 G11).
    #[must_use]
    pub fn to_field(&self) -> CookedTerrainField {
        let cell = |cell: &ArchivedCookedFieldCell| CookedFieldCell {
            coord: cell.coord(),
            heights: cell.heights.iter().map(|height| height.to_native()).collect(),
            holes: cell.holes.iter().map(|word| word.to_native()).collect(),
        };
        CookedTerrainField {
            spacing: self.spacing.to_native(),
            side: self.side.to_native(),
            height_min: self.height_min.to_native(),
            height_max: self.height_max.to_native(),
            cells: self.cells.iter().map(cell).collect(),
        }
    }

    /// A height in metres ([`metres`]).
    #[must_use]
    pub fn metres(&self, value: u16) -> f32 {
        metres(value, self.height_min.to_native(), self.height_max.to_native())
    }

    /// The ground's height at world `(x, z)` in metres ([`CookedTerrainField::height_at`]).
    #[must_use]
    pub fn height_at(&self, x: f32, z: f32) -> Option<f32> {
        let shape = FieldShape {
            side: self.side.to_native(),
            spacing: self.spacing.to_native(),
            min: self.height_min.to_native(),
            max: self.height_max.to_native(),
        };
        shape.height_at(x, z, |coord| self.cell(coord))
    }

    /// Checks what a reader leans on, against the zone's `grid`: the spacing, a side the grid's cells give, a
    /// real range, cells ascending, each holding its counts with its spare bits clear, and equal heights along
    /// every edge two cells share.
    pub(crate) fn validate(&self, grid: Grid) -> Result<(), ZoneError> {
        let invalid = |problem: String| ZoneError::invalid("terrain", problem);
        if self.spacing.to_native() != SPACING {
            return Err(invalid(format!("its spacing is {} m", self.spacing.to_native())));
        }
        let side = self.side.to_native();
        if tile_side(grid) != Ok(side) {
            return Err(invalid(format!("{side} samples a side isn't a {} m cell's", grid.cell_size)));
        }
        let (min, max) = (self.height_min.to_native(), self.height_max.to_native());
        if (HeightRange { min, max }).check().is_err() {
            return Err(invalid(format!("its heights span {min} to {max} m")));
        }
        if self.cells.is_empty() || self.cells.len() > MAX_TILES {
            return Err(invalid(format!("{} cells isn't from 1 to {MAX_TILES}", self.cells.len())));
        }
        if self.cells.windows(2).any(|pair| pair[0].coord() >= pair[1].coord()) {
            return Err(invalid("its cells aren't by ascending cell, each once".to_owned()));
        }
        let samples = side as usize * side as usize;
        let squares = (side as usize - 1) * (side as usize - 1);
        let limit = f64::from(MAX_COORDINATE);
        let reach = |cell: f64| cell * f64::from(grid.cell_size);
        for cell in self.cells.iter() {
            let [x, z] = cell.coord();
            let invalid = |problem: &str| ZoneError::invalid("terrain", format!("cell ({x}, {z}) {problem}"));
            let [x0, z0] = [x, z].map(f64::from);
            if reach(x0) < -limit || reach(z0) < -limit || reach(x0 + 1.0) > limit || reach(z0 + 1.0) > limit
            {
                return Err(invalid(&format!(
                    "reaches past {MAX_COORDINATE} m of {} m cells",
                    grid.cell_size
                )));
            }
            if cell.heights.len() != samples || cell.holes.len() != hole_words(side) {
                return Err(invalid("doesn't hold its side's samples and squares"));
            }
            if !squares.is_multiple_of(32)
                && cell.holes.last().is_some_and(|word| word.to_native() >> (squares % 32) != 0)
            {
                return Err(invalid("sets a spare bit of its holes"));
            }
        }
        let height = |cell: &ArchivedCookedFieldCell, i: u32, j: u32| {
            cell.heights[(j * side + i) as usize].to_native()
        };
        for cell in self.cells.iter() {
            let [x, z] = cell.coord();
            let east = x.checked_add(1).and_then(|x| self.cell(CellCoord { x, z }));
            let north = z.checked_add(1).and_then(|z| self.cell(CellCoord { x, z }));
            let edge = (0..side).find(|&k| {
                east.is_some_and(|east| height(cell, side - 1, k) != height(east, 0, k))
                    || north.is_some_and(|north| height(cell, k, side - 1) != height(north, k, 0))
            });
            if let Some(k) = edge {
                return Err(invalid(format!(
                    "cell ({x}, {z})'s heights differ from a neighbour's at edge sample {k}"
                )));
            }
        }
        Ok(())
    }
}

impl ArchivedCookedFieldCell {
    /// `[x, z]`.
    #[must_use]
    pub fn coord(&self) -> [i32; 2] {
        self.coord.each_ref().map(|value| value.to_native())
    }

    /// Whether the square whose −X, −Z sample is `(i, j)` is a hole: `i` and `j` below the side less one.
    #[must_use]
    pub fn is_hole(&self, side: u32, i: u32, j: u32) -> bool {
        let square = (j * (side - 1) + i) as usize;
        self.holes[square / 32].to_native() >> (square % 32) & 1 == 1
    }
}

/// The layers a terrain's cooked tiles paint, as a footstep reads them (M6 W13b): each tile's control map kept
/// whole but its square bits (the low 16 bits a sample: base layer, overlay layer, blend), and the layer that
/// weighs most at a point ([`Self::layer_at`]). It's the drawn blend's weighing without its noise or the slope
/// rule, which are the look's ([`Self::layer_at`] says how), so a foot hears the layer painted under it.
///
/// Built from the presentation's tiles, which a stage holds on the CPU, with no renderer: on the mobile cook they
/// hold every second sample, so there a kind's edge can fall up to a sample (2 m) from the desktop's. Footsteps
/// are presentation and enter no checksum. A 64 m cell keeps 65² × 2 = 8,450 bytes at 1 m.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GroundLayers {
    /// Between samples, in metres.
    spacing: f32,
    /// A tile's samples a side.
    side: u32,
    /// Each tile's `[x, z]` and its control map's low 16 bits, by ascending `[x, z]`.
    cells: Vec<([i32; 2], Vec<u16>)>,
}

impl GroundLayers {
    /// The layers of `tiles`, a zone's cooked tiles: refused if two differ in their spacing or side, or a cell
    /// comes twice.
    pub fn of_tiles<'a>(tiles: impl IntoIterator<Item = &'a ArchivedTerrainTile>) -> Result<Self, ZoneError> {
        let mut layers = Self::default();
        for tile in tiles {
            let (spacing, side) = (tile.spacing.to_native(), tile.side.to_native());
            if layers.cells.is_empty() {
                (layers.spacing, layers.side) = (spacing, side);
            } else if (spacing, side) != (layers.spacing, layers.side) {
                let problem =
                    format!("a tile of {side} samples {spacing} m apart among others' {}", layers.side);
                return Err(ZoneError::invalid("terrain", problem));
            }
            let control = tile.control.iter().map(|bits| bits.to_native() as u16).collect();
            layers.cells.push((tile.coord.each_ref().map(|value| value.to_native()), control));
        }
        layers.cells.sort_unstable_by_key(|(coord, _)| *coord);
        if layers.cells.windows(2).any(|pair| pair[0].0 == pair[1].0) {
            return Err(ZoneError::invalid("terrain", "a cell's tile comes twice".to_owned()));
        }
        Ok(layers)
    }

    /// Whether it holds no tile.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// Takes `control`, a control map's low 16 bits, as cell `coord`'s (M6 W14c: a live terrain push): whether it
    /// held that cell with as many samples, and so took it. A cell it lacks, or a map of another size, changes
    /// nothing.
    pub fn lay_cell(&mut self, coord: [i32; 2], control: &[u16]) -> bool {
        let Ok(found) = self.cells.binary_search_by_key(&coord, |(coord, _)| *coord) else { return false };
        let held = &mut self.cells[found].1;
        if held.len() != control.len() {
            return false;
        }
        held.copy_from_slice(control);
        true
    }

    /// What it holds on the heap, in bytes: each tile's control bits and its place in the list (M6 W13c), what the
    /// memory ledger counts it as.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        let tile = size_of::<([i32; 2], Vec<u16>)>();
        self.cells.iter().map(|(_, control)| (tile + control.len() * 2) as u64).sum()
    }

    /// The index in the terrain's layer table of the layer that weighs most at world `(x, z)`, `None` off its
    /// tiles: as the drawn blend weighs its square (`terrain_draw.wgsl`'s `terrain_weights`), each of the
    /// square's four corners by its bilinear weight, its base by one less its blend and its overlay by its
    /// blend, the least index winning a tie. The cell's −X −Z corner is at its coordinate times its size.
    /// Allocates nothing.
    #[must_use]
    pub fn layer_at(&self, x: f32, z: f32) -> Option<u8> {
        if self.side < 2 || !(x.is_finite() && z.is_finite()) {
            return None;
        }
        let squares = self.side - 1;
        let size = squares as f32 * self.spacing;
        let (cell_x, cell_z) = ((x / size).floor(), (z / size).floor());
        if cell_x.abs() > MAX_COORDINATE || cell_z.abs() > MAX_COORDINATE {
            return None;
        }
        let coord = [cell_x as i32, cell_z as i32];
        let found = self.cells.binary_search_by_key(&coord, |(coord, _)| *coord).ok()?;
        let control = &self.cells[found].1;
        let local = |value: f32, cell: f32| ((value - cell * size) / self.spacing).clamp(0.0, squares as f32);
        let (u, v) = (local(x, cell_x), local(z, cell_z));
        // The square's −X −Z sample, held below the last so its +X +Z corner is a sample.
        let (i, j) = ((u as u32).min(squares - 1), (v as u32).min(squares - 1));
        let (s, t) = (u - i as f32, v - j as f32);
        let corners = [
            ((i, j), (1.0 - s) * (1.0 - t)),
            ((i + 1, j), s * (1.0 - t)),
            ((i, j + 1), (1.0 - s) * t),
            ((i + 1, j + 1), s * t),
        ];
        let mut weights = [0.0_f32; MAX_LAYERS];
        for ((i, j), weight) in corners {
            let bits = control[(j * self.side + i) as usize];
            let blend = f32::from(bits >> 8) / 255.0;
            weights[usize::from(bits & 7)] += weight * (1.0 - blend);
            weights[usize::from(bits >> 4 & 7)] += weight * blend;
        }
        let mut best = 0;
        for layer in 1..MAX_LAYERS {
            if weights[layer] > weights[best] {
                best = layer;
            }
        }
        Some(best as u8)
    }
}

/// The presentation's terrain (see the [module docs](self#what-a-cook-makes)): its layer table and a tile a cell
/// at this cook's spacing.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedZoneTerrain {
    /// The layer table (`.sterrainlayers`), by its sidecar's ID.
    pub layers: AssetId,
    /// Between this cook's samples, in metres: 1 on the desktop cook, 2 on the mobile.
    pub spacing: f32,
    /// This cook's tiles' samples a side.
    pub side: u32,
    /// What a height of 0 is, in metres, as the simulation's.
    pub height_min: f32,
    /// What a height of 65,535 is.
    pub height_max: f32,
    /// A tile for each of the simulation's cells, in its order.
    pub cells: Vec<CookedTerrainCell>,
}

/// A cell's tile, a sub-asset of the zone (`town.terrain.2.-1.sterrain`).
#[derive(Clone, Copy, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedTerrainCell {
    /// `[x, z]`.
    pub coord: [i32; 2],
    pub tile: AssetId,
}

impl ArchivedCookedZoneTerrain {
    /// Checks it against the simulation's field: a cook's spacing (1 m or 2 m), the side that spacing gives the
    /// field's, the field's range and a tile for each of its cells, in its order.
    pub(crate) fn validate(&self, field: &ArchivedCookedTerrainField) -> Result<(), ZoneError> {
        let invalid = |problem: String| ZoneError::invalid("terrain", problem);
        let spacing = self.spacing.to_native();
        let step = if spacing == SPACING {
            1
        } else if spacing == SPACING * MOBILE_STEP as f32 {
            MOBILE_STEP
        } else {
            return Err(invalid(format!("its tiles' spacing is {spacing} m")));
        };
        let side = self.side.to_native();
        if side != (field.side.to_native() - 1) / step + 1 {
            return Err(invalid(format!(
                "its tiles' {side} samples a side aren't its field's at {spacing} m"
            )));
        }
        if self.height_min != field.height_min || self.height_max != field.height_max {
            return Err(invalid("its tiles' heights span another range than its field's".to_owned()));
        }
        let cells = self.cells.iter().map(|cell| cell.coord.each_ref().map(|value| value.to_native()));
        if !cells.eq(field.cells.iter().map(ArchivedCookedFieldCell::coord)) {
            return Err(invalid("its tiles aren't one for each of its field's cells, in order".to_owned()));
        }
        Ok(())
    }

    /// Its layer table and tiles: what a renderer asks for.
    pub fn references(&self) -> impl Iterator<Item = AssetId> + '_ {
        std::iter::once(self.layers).chain(self.cells.iter().map(|cell| cell.tile))
    }
}

/// Holds every edge two of `tiles` share to the same samples, naming the first that differs and its channel: the
/// heights, the control map (but its hole and no-navigation bits, which are each square's, keyed by its −X −Z
/// sample, so a tile's last column and row hold none), the tint and the cover. `tiles` are by cell, each `side`
/// samples a side.
pub fn check_seams<'a>(
    tiles: impl Iterator<Item = (CellCoord, &'a TileFile)> + Clone,
) -> Result<(), ZoneError> {
    let by_cell: std::collections::BTreeMap<CellCoord, &TileFile> = tiles.clone().collect();
    for (cell, tile) in tiles {
        let side = tile.side;
        let east = cell.x.checked_add(1).map(|x| (CellCoord { x, z: cell.z }, "+X"));
        let north = cell.z.checked_add(1).map(|z| (CellCoord { x: cell.x, z }, "+Z"));
        for (neighbour, which) in east.into_iter().chain(north) {
            let Some(other) = by_cell.get(&neighbour) else { continue };
            let differs = (0..side).find_map(|k| {
                let ((i, j), (oi, oj)) =
                    if which == "+X" { ((side - 1, k), (0, k)) } else { ((k, side - 1), (k, 0)) };
                let (ours, theirs) = (tile.index_of(i, j), other.index_of(oi, oj));
                let square = Control::HOLE | Control::NO_NAVIGATION;
                [
                    ("heights", tile.heights[ours] != other.heights[theirs]),
                    ("control", (tile.control[ours] & !square) != (other.control[theirs] & !square)),
                    ("tint", tile.tint[ours] != other.tint[theirs]),
                    ("cover", tile.cover[ours] != other.cover[theirs]),
                ]
                .into_iter()
                .find_map(|(channel, differs)| differs.then_some((k, channel)))
            });
            if let Some((k, channel)) = differs {
                let problem = format!(
                    "cell ({}, {})'s {which} edge's {channel} differs from cell ({}, {})'s at sample {k}: \
                     neighbours share their edge samples",
                    cell.x, cell.z, neighbour.x, neighbour.z
                );
                return Err(ZoneError::invalid("tiles", problem));
            }
        }
    }
    Ok(())
}

/// The simulation's cell of a source tile: its heights whole and a bit a square of its holes.
#[must_use]
pub fn field_cell(coord: CellCoord, tile: &TileFile) -> CookedFieldCell {
    let side = tile.side;
    let mut holes = vec![0u32; hole_words(side)];
    for j in 0..side - 1 {
        for i in 0..side - 1 {
            if tile.control(i, j).hole {
                let square = (j * (side - 1) + i) as usize;
                holes[square / 32] |= 1 << (square % 32);
            }
        }
    }
    CookedFieldCell { coord: [coord.x, coord.z], heights: tile.heights.clone(), holes }
}

/// The part a cell's tile is among its zone's sub-assets: `terrain/<x>/<z>`. Never changed: its ID is derived
/// from it.
#[must_use]
pub fn terrain_part(cell: CellCoord) -> String {
    format!("terrain/{}/{}", cell.x, cell.z)
}

#[cfg(test)]
mod tests;
