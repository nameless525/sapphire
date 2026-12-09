//! A zone's terrain in the cook (M6 W12a): its document, layer table and tiles read and checked as the zone is
//! planned, a tile a cell cooked at the cook's spacing, and both halves of the `.szone`'s terrain.
//!
//! The formats and their checks are `sapphire_zone::terrain`'s. This module finds the sources a zone's `terrain`
//! names among the tree's, by their sidecars' IDs, and holds every byte the plan read to its hash on every cook,
//! so a save since the plan cooks again from the top rather than into a key that doesn't hold it.
//!
//! - **A tile's key** holds its cell, the tile's bytes, the range and the layer table's bytes (its layer count
//!   bounds the control map), and the cook: a save to one tile recooks that cell's tile and the `.szone`.
//! - **The `.szone`'s key** holds the terrain document, the layer table and every tile, since its simulation's
//!   half holds every cell's heights and its presentation the cook's spacing.
//! - **The navmesh's key** holds what its bake reads of the terrain ([`TerrainPlan::navigation_recipe`]): the
//!   range, the side, and each cell's heights and the hole and no-navigation bits of its control map, so a
//!   height edit or a no-navigation paint bakes again and a paint of a layer, a tint or grass doesn't.
//!
//! Each tile is checked on every cook it's read by: its header, its side against the zone's cells, its control
//! maps' spare bits, its layers against the table and its last column and row; the `.szone`'s cook holds every
//! shared edge to equal samples ([`sapphire_zone::terrain::check_seams`]), and its simulation half, the field
//! inline, to half the zones' pool on the phones, so a zone change holds two zones
//! ([`TerrainPlan::hold_to_budget`]).
//!
//! # The navigation bake (M6 W12c)
//!
//! [`TerrainPlan::navigation_ground`] makes the triangles a zone's navmesh bakes over beside its colliders: each
//! square's two by [`SQUARE_TRIANGLES`], in the field's cell order, its corners where the collision world stands
//! them (a cell's −X −Z corner at its coordinate times its size, a sample a spacing on, its height by
//! [`metres`]), so a navmesh never stands where the ground doesn't. A hole square has none. The others are
//! rolling ground ([`Ground::rolling`]), whose polygons are flagged as the ground's, so the runtime reads their
//! height from the field. A no-navigation square has both, kept off ([`Ground::kept_off`]): solid in
//! the bake's voxels, as it is to a body, and never walked.

use std::borrow::Borrow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use sapphire_assets::{AssetBudgets, AssetId, AssetKind};
use sapphire_zone::grid::CellCoord;
use sapphire_zone::terrain::{
    Control, CookedTerrainCell, CookedTerrainField, CookedZoneTerrain, MOBILE_STEP, SPACING,
    SQUARE_TRIANGLES, TerrainDocument, TerrainLayersDocument, TerrainTile, TileFile, check_seams, halve,
    metres, terrain_part,
};
use sapphire_zone::{ZoneDocument, ZoneError};
use serde::Serialize;

use super::ZoneCookError;
use crate::cache::Stage;
use crate::cook::Cook;
use crate::meta::{ImportSettings, SourceAsset};
use crate::nav::Ground;

/// A terrain's field as a navmesh's ground heights ([`sapphire_nav::GroundHeights`]): the bake's seeds and the
/// cook's patrol checks find a character over the ground as the runtime does (M6 W12c).
pub struct FieldHeights(pub CookedTerrainField);

impl sapphire_nav::GroundHeights for FieldHeights {
    fn height_at(&self, x: f32, z: f32) -> Option<f32> {
        self.0.height_at(x, z)
    }
}

/// What reads a zone's tiles and makes its terrain. Bump the version whenever that changes output for the same
/// tiles.
pub const TERRAIN_COOKER: Stage = Stage { name: "sterrain", version: 2 };

/// A source the plan read, by its sidecar's ID: its file and what its bytes hashed to.
#[derive(Clone, Debug)]
pub struct ReadFile {
    pub id: AssetId,
    pub path: PathBuf,
    pub hash: blake3::Hash,
}

/// What a zone's `terrain` plans: its document, its layer table and a tile a cell.
pub struct TerrainPlan {
    pub document: ReadFile,
    pub layers: ReadFile,
    terrain: TerrainDocument,
    /// Its table's layers' names in order (M6 W13b): how many there are, which a control map's indices stay
    /// below, and what a zone's `surfaces.layers` name a layer by.
    layer_names: Vec<String>,
    /// A source tile's samples a side.
    side: u32,
    cell_size: f32,
    /// Each cell's tile, by ascending `[x, z]`.
    tiles: Vec<(CellCoord, ReadFile)>,
    /// What keys the navmesh of its zone: [`TerrainPlan::navigation_recipe`].
    navigation: blake3::Hash,
    /// What keys its zone's water: [`TerrainPlan::bed_recipe`].
    bed: blake3::Hash,
}

/// What keys a cell's tile in place of the zone's document.
#[derive(Serialize)]
struct TileRecipe {
    cell: [i32; 2],
    side: u32,
    heights: [f32; 2],
    tile: [u8; 32],
    layers: [u8; 32],
    /// The mesh the entry names to stand in for the tile, cooked into it (M6 W13a).
    stand_in: Option<AssetId>,
}

impl TerrainPlan {
    /// Reads and checks the terrain document `id` names among `sources`, its layer table and its tiles, against
    /// the zone `zone`.
    pub fn read<S: Borrow<SourceAsset>>(
        id: AssetId,
        zone: &ZoneDocument,
        sources: &HashMap<AssetId, S>,
    ) -> Result<Self, ZoneCookError> {
        let find = |id: AssetId, field: &str, what: &str, is: fn(&ImportSettings) -> bool| {
            let source = sources
                .get(&id)
                .map(Borrow::borrow)
                .filter(|source: &&SourceAsset| is(&source.meta.importer));
            source.ok_or_else(|| {
                ZoneCookError::invalid(field, format!("{id} isn't {what} of this content tree"))
            })
        };
        let read = |source: &SourceAsset| {
            let path = source.path.clone();
            let bytes = std::fs::read(&path)
                .map_err(|error| ZoneCookError::Read { path: path.clone(), source: error })?;
            Ok::<_, ZoneCookError>((ReadFile { id: source.meta.id, path, hash: blake3::hash(&bytes) }, bytes))
        };
        let (document, bytes) = read(find(id, "terrain", "a terrain document", |importer| {
            matches!(importer, ImportSettings::Terrain(_))
        })?)?;
        let blame = |path: &Path| {
            let path = path.to_owned();
            move |source: ZoneError| ZoneCookError::Terrain { path: path.clone(), source }
        };
        let terrain = std::str::from_utf8(&bytes)
            .map_err(ZoneCookError::Encoding)
            .and_then(|text| TerrainDocument::from_ron(text).map_err(blame(&document.path)))?;
        let side = terrain.check_grid(zone.grid).map_err(blame(&document.path))?;
        let (layers, layer_bytes) =
            read(find(terrain.layers, "terrain.layers", "a terrain layer table", |importer| {
                matches!(importer, ImportSettings::TerrainLayers(_))
            })?)?;
        let table = std::str::from_utf8(&layer_bytes)
            .map_err(ZoneCookError::Encoding)
            .and_then(|text| TerrainLayersDocument::from_ron(text).map_err(blame(&layers.path)))?;
        let mut tiles = Vec::with_capacity(terrain.tiles.len());
        let mut navigation = blake3::Hasher::new();
        navigation.update(&side.to_le_bytes());
        navigation.update(&terrain.heights.min.to_bits().to_le_bytes());
        navigation.update(&terrain.heights.max.to_bits().to_le_bytes());
        let mut bed = navigation.clone();
        for (cell, tile) in terrain.tiles_by_cell() {
            let field = format!("terrain.tiles ({}, {})", cell.x, cell.z);
            let source = find(tile, &field, "a terrain tile", |importer| {
                matches!(importer, ImportSettings::TerrainTile(_))
            })?;
            let (file, bytes) = read(source)?;
            for (hash, mask) in
                [(&mut navigation, Control::HOLE | Control::NO_NAVIGATION), (&mut bed, Control::HOLE)]
            {
                hash.update(&cell.x.to_le_bytes());
                hash.update(&cell.z.to_le_bytes());
                hash_ground(hash, &bytes, &file.hash, mask);
            }
            tiles.push((cell, file));
        }
        Ok(Self {
            document,
            layers,
            layer_names: table.layers.iter().map(|layer| layer.name.clone()).collect(),
            side,
            cell_size: zone.grid.cell_size,
            terrain,
            tiles,
            navigation: navigation.finalize(),
            bed: bed.finalize(),
        })
    }

    /// Its layer table's layers' names, in the table's order (M6 W13b).
    pub fn layer_names(&self) -> &[String] {
        &self.layer_names
    }

    /// Each cell's tile, by ascending `[x, z]`.
    pub fn cells(&self) -> impl Iterator<Item = CellCoord> + '_ {
        self.tiles.iter().map(|(cell, _)| *cell)
    }

    /// Each tile source the plan read, by ascending cell.
    pub fn tile_files(&self) -> impl Iterator<Item = &ReadFile> {
        self.tiles.iter().map(|(_, file)| file)
    }

    fn tile_file(&self, cell: CellCoord) -> &ReadFile {
        let index = self.tiles.binary_search_by_key(&cell, |(cell, _)| *cell).expect("a planned cell");
        &self.tiles[index].1
    }

    /// What keys a cell's tile in place of the zone's document: its cell, the tile, the range and the table.
    pub fn recipe(&self, cell: CellCoord) -> blake3::Hash {
        let recipe = TileRecipe {
            cell: [cell.x, cell.z],
            side: self.side,
            heights: [self.terrain.heights.min, self.terrain.heights.max],
            tile: *self.tile_file(cell).hash.as_bytes(),
            layers: *self.layers.hash.as_bytes(),
            stand_in: self.stand_in(cell),
        };
        blake3::hash(
            &sapphire_serialize::postcard::to_allocvec(&recipe).expect("a tile's recipe always encodes"),
        )
    }

    /// What keys the navmesh of its zone, beside the zone's own navigation recipe: the range, the side, and each
    /// cell's heights and hole and no-navigation bits, as the plan read them.
    pub fn navigation_recipe(&self) -> blake3::Hash {
        self.navigation
    }

    /// What keys its zone's water beside each body's own recipe (M6 W13a): the range, the side, and each cell's
    /// heights and hole bits, as the plan read them, so a sculpt or a hole recooks the water over it and a paint
    /// of a layer, a tint, grass or no-navigation doesn't.
    pub fn bed_recipe(&self) -> blake3::Hash {
        self.bed
    }

    /// The simulation's field, as the `.szone` holds it: every cell's heights whole and its holes, every tile
    /// checked and every shared edge held equal. What the water's beds lie on (M6 W13a) and a zone's plants stand
    /// on (M6 G2b).
    pub fn field(&self) -> Result<CookedTerrainField, ZoneCookError> {
        Ok(self.field_of(&self.seamed_tiles()?))
    }

    /// Reads a cell's tile as the plan read it and checks it.
    fn tile(&self, cell: CellCoord) -> Result<TileFile, ZoneCookError> {
        let file = self.tile_file(cell);
        let bytes = std::fs::read(&file.path)
            .map_err(|source| ZoneCookError::Read { path: file.path.clone(), source })?;
        // What's cooked is the tile the plan read: a save since then cooks again from the top.
        if blake3::hash(&bytes) != file.hash {
            return Err(ZoneCookError::SourceChanged { path: file.path.clone() });
        }
        let error = |source| ZoneCookError::Tile { path: file.path.clone(), cell: [cell.x, cell.z], source };
        let tile = TileFile::read(&bytes).map_err(error)?;
        tile.check(self.side, self.cell_size, self.layer_names.len()).map_err(error)?;
        Ok(tile)
    }

    /// How many source samples a sample of `cook`'s tiles is: every one on the desktop, every second on a phone.
    fn step(cook: Cook) -> u32 {
        match cook {
            Cook::Desktop => 1,
            Cook::Mobile => MOBILE_STEP,
        }
    }

    /// Whether the mesh `id` stands in for a tile: the ground a zone's plants stand on, which they don't keep
    /// off as they do the zone's other mesh instances (M6 G2c).
    pub fn stands_in(&self, id: AssetId) -> bool {
        self.terrain.tiles.iter().any(|entry| entry.stand_in == Some(id))
    }

    /// The mesh a cell's entry names to stand in for its tile, if any: cooked into the tile, so in its recipe.
    fn stand_in(&self, cell: CellCoord) -> Option<AssetId> {
        (self.terrain.tiles.iter())
            .find(|entry| entry.cell == [cell.x, cell.z])
            .and_then(|entry| entry.stand_in)
    }

    /// A cell's tile at `cook`'s spacing, cooked (`.sterrain`), read back through the runtime's check.
    pub fn cook_tile(&self, cell: CellCoord, cook: Cook) -> Result<Vec<u8>, ZoneCookError> {
        let tile = self.tile(cell)?;
        let step = Self::step(cook);
        let tile = if step == 1 { tile } else { halve(&tile) };
        let heights = self.terrain.heights;
        let stand_in = self.stand_in(cell);
        let cooked = TerrainTile::of(cell, tile, step, [heights.min, heights.max], stand_in).to_cooked()?;
        TerrainTile::read(&cooked)?;
        Ok(cooked.into_vec())
    }

    /// Both halves of the `.szone`'s terrain on `cook`: every cell's heights whole and its holes for the
    /// simulation, the same on every cook, and the table and each cell's tile (zone `zone`'s sub-assets) at the
    /// cook's spacing for the presentation. Every shared edge is held to equal heights.
    pub fn cook_halves(
        &self,
        zone: AssetId,
        cook: Cook,
    ) -> Result<(CookedTerrainField, CookedZoneTerrain), ZoneCookError> {
        let tiles = self.seamed_tiles()?;
        let heights = self.terrain.heights;
        let field = self.field_of(&tiles);
        let step = Self::step(cook);
        let presentation = CookedZoneTerrain {
            layers: self.layers.id,
            spacing: SPACING * step as f32,
            side: (self.side - 1) / step + 1,
            height_min: heights.min,
            height_max: heights.max,
            cells: (tiles.iter())
                .map(|(cell, _)| CookedTerrainCell { coord: [cell.x, cell.z], tile: tile_id(zone, *cell) })
                .collect(),
        };
        Ok((field, presentation))
    }

    /// Every cell's tile, each checked, and every shared edge held to equal samples.
    fn seamed_tiles(&self) -> Result<Vec<(CellCoord, TileFile)>, ZoneCookError> {
        let tiles: Vec<(CellCoord, TileFile)> =
            self.cells().map(|cell| self.tile(cell).map(|tile| (cell, tile))).collect::<Result<_, _>>()?;
        check_seams(tiles.iter().map(|(cell, tile)| (*cell, tile)))
            .map_err(|source| ZoneCookError::Terrain { path: self.document.path.clone(), source })?;
        Ok(tiles)
    }

    /// The simulation's field of `tiles`: every cell's heights whole and its holes.
    fn field_of(&self, tiles: &[(CellCoord, TileFile)]) -> CookedTerrainField {
        CookedTerrainField::of_tiles(
            self.side,
            self.terrain.heights,
            tiles.iter().map(|(cell, tile)| (*cell, tile)),
        )
    }

    /// The terrain's triangles for its zone's navmesh (see [the module docs](self#the-navigation-bake-m6-w12c)):
    /// the field's, as the `.szone` holds it, in its cell order, a square's two at a time, its holes left out and
    /// its no-navigation squares kept off.
    pub fn navigation_ground(&self) -> Result<(Ground, FieldHeights), ZoneCookError> {
        let tiles = self.seamed_tiles()?;
        let field = self.field_of(&tiles);
        let (side, spacing) = (field.side, field.spacing);
        let size = (side - 1) as f32 * spacing;
        let mut ground = Ground::default();
        for (cell, (_, tile)) in field.cells.iter().zip(&tiles) {
            let origin = cell.coord.map(|coord| coord as f32 * size);
            let corner = |i: u32, j: u32| {
                let height =
                    metres(cell.heights[(j * side + i) as usize], field.height_min, field.height_max);
                [origin[0] + i as f32 * spacing, height, origin[1] + j as f32 * spacing]
            };
            for j in 0..side - 1 {
                for i in 0..side - 1 {
                    let square = (j * (side - 1) + i) as usize;
                    if cell.holes[square / 32] >> (square % 32) & 1 == 1 {
                        continue;
                    }
                    let into = if tile.control(i, j).no_navigation {
                        &mut ground.kept_off
                    } else {
                        &mut ground.rolling
                    };
                    into.extend(
                        SQUARE_TRIANGLES.map(|triangle| triangle.map(|[di, dj]| corner(i + di, j + dj))),
                    );
                }
            }
        }
        Ok((ground, FieldHeights(field)))
    }
}

/// Adds what a ground's reader takes of a tile's `bytes` to `hash`: its heights and each sample's control bits
/// under `mask` (a navmesh's bake its hole and no-navigation bits, the water's bed its hole bits), each channel in
/// one update (little-endian, as the tile holds them), so a cook where nothing changed pays two calls a tile
/// rather than one a sample. A tile that doesn't read adds its whole file's hash: every cook that reads it
/// refuses it.
fn hash_ground(hash: &mut blake3::Hasher, bytes: &[u8], file: &blake3::Hash, mask: u32) {
    let Ok(tile) = TileFile::read(bytes) else {
        hash.update(file.as_bytes());
        return;
    };
    let heights: Vec<u8> = tile.heights.iter().flat_map(|height| height.to_le_bytes()).collect();
    hash.update(&heights);
    let control: Vec<u8> = tile.control.iter().flat_map(|control| (control & mask).to_le_bytes()).collect();
    hash.update(&control);
}

/// What a zone's simulation half may take, its field inline: half the zones' pool on the phones, so a zone change
/// holds the outgoing zone and the incoming one together. The simulation half is the same bytes on every cook, so
/// the phones' pool binds every cook (the desktops' is the same 16 MiB). 8 MiB: about 930 cells of 64 m.
pub const SIMULATION_BUDGET: u64 = AssetBudgets::MOBILE.resident[AssetKind::Zone.index()] / 2;

impl TerrainPlan {
    /// Holds a zone's simulation half, `simulation` bytes with its field inline, to [`SIMULATION_BUDGET`], half
    /// the zones' pool on the phones, so a zone change holds the outgoing zone and the incoming one together.
    /// Refused by `terrain.cells`, naming the size and the budget.
    pub fn hold_to_budget(&self, simulation: usize) -> Result<(), ZoneCookError> {
        hold_to(simulation, SIMULATION_BUDGET)
            .map_err(|source| ZoneCookError::Terrain { path: self.document.path.clone(), source })
    }
}

/// [`TerrainPlan::hold_to_budget`] against `budget` bytes.
pub(crate) fn hold_to(simulation: usize, budget: u64) -> Result<(), ZoneError> {
    if !u64::try_from(simulation).is_ok_and(|size| size <= budget) {
        let problem = format!(
            "the zone's simulation half, its field inline, is {simulation} bytes, past the {budget} a zone may \
             hold, half the zones' pool on the phones, so that a zone change holds two zones: a larger world is \
             more zones"
        );
        return Err(ZoneError::Invalid { field: "cells".to_owned(), problem });
    }
    Ok(())
}

/// The most bytes a zone's navmesh may have: half the navmeshes' pool on the phones, so that a zone change holds
/// the outgoing zone's and the incoming one's together (M6 W12c). At about 4.5 KB a 64 m cell of terrain, about
/// the 930 cells [`SIMULATION_BUDGET`] already allows.
pub const NAVIGATION_BUDGET: u64 = AssetBudgets::MOBILE.resident[AssetKind::NavMesh.index()] / 2;

/// Holds a zone's cooked navmesh, `navmesh` bytes, to [`NAVIGATION_BUDGET`], refused by its document's
/// `navigation`.
pub fn hold_navigation_to_budget(navmesh: usize) -> Result<(), ZoneError> {
    hold_navigation_to(navmesh, NAVIGATION_BUDGET)
}

/// [`hold_navigation_to_budget`] against `budget` bytes.
pub(crate) fn hold_navigation_to(navmesh: usize, budget: u64) -> Result<(), ZoneError> {
    if !u64::try_from(navmesh).is_ok_and(|size| size <= budget) {
        let problem = format!(
            "the zone's navmesh is {navmesh} bytes, past the {budget} a zone's may hold, half the navmeshes' pool \
             on the phones, so that a zone change holds two zones' navmeshes: a larger world is more zones"
        );
        return Err(ZoneError::Invalid { field: "navigation".to_owned(), problem });
    }
    Ok(())
}

/// The ID of a zone's cell's tile.
pub fn tile_id(zone: AssetId, cell: CellCoord) -> AssetId {
    zone.sub_asset(&terrain_part(cell))
}

/// The file a cell's tile cooks to: `town.zone.ron` → `town.terrain.2.-1.sterrain`.
pub fn tile_path(relative: &Path, cell: CellCoord, extension: &str) -> PathBuf {
    relative.with_file_name(format!("{}.terrain.{}.{}.{extension}", super::stem(relative), cell.x, cell.z))
}
