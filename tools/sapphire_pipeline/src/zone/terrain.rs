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
//!
//! Each tile is checked on every cook it's read by: its header, its side against the zone's cells, its control
//! maps' spare bits, its layers against the table and its last column and row; the `.szone`'s cook holds every
//! shared edge to equal samples ([`sapphire_zone::terrain::check_seams`]), and its simulation half, the field
//! inline, to half the zones' pool on the phones, so a zone change holds two zones
//! ([`TerrainPlan::hold_to_budget`]).

use std::borrow::Borrow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use sapphire_assets::{AssetBudgets, AssetId, AssetKind};
use sapphire_zone::grid::CellCoord;
use sapphire_zone::terrain::{
    CookedTerrainCell, CookedTerrainField, CookedZoneTerrain, MOBILE_STEP, SPACING, TerrainDocument,
    TerrainLayersDocument, TerrainTile, TileFile, check_seams, field_cell, halve, terrain_part,
};
use sapphire_zone::{ZoneDocument, ZoneError};
use serde::Serialize;

use super::ZoneCookError;
use crate::cache::Stage;
use crate::cook::Cook;
use crate::meta::{ImportSettings, SourceAsset};

/// What reads a zone's tiles and makes its terrain. Bump the version whenever that changes output for the same
/// tiles.
pub const TERRAIN_COOKER: Stage = Stage { name: "sterrain", version: 1 };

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
    /// How many layers the table holds, which a control map's indices stay below.
    layer_count: usize,
    /// A source tile's samples a side.
    side: u32,
    cell_size: f32,
    /// Each cell's tile, by ascending `[x, z]`.
    tiles: Vec<(CellCoord, ReadFile)>,
}

/// What keys a cell's tile in place of the zone's document.
#[derive(Serialize)]
struct TileRecipe {
    cell: [i32; 2],
    side: u32,
    heights: [f32; 2],
    tile: [u8; 32],
    layers: [u8; 32],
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
        for (cell, tile) in terrain.tiles_by_cell() {
            let field = format!("terrain.tiles ({}, {})", cell.x, cell.z);
            let source = find(tile, &field, "a terrain tile", |importer| {
                matches!(importer, ImportSettings::TerrainTile(_))
            })?;
            tiles.push((cell, read(source)?.0));
        }
        Ok(Self {
            document,
            layers,
            layer_count: table.layers.len(),
            side,
            cell_size: zone.grid.cell_size,
            terrain,
            tiles,
        })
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
        };
        blake3::hash(
            &sapphire_serialize::postcard::to_allocvec(&recipe).expect("a tile's recipe always encodes"),
        )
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
        tile.check(self.side, self.cell_size, self.layer_count).map_err(error)?;
        Ok(tile)
    }

    /// How many source samples a sample of `cook`'s tiles is: every one on the desktop, every second on a phone.
    fn step(cook: Cook) -> u32 {
        match cook {
            Cook::Desktop => 1,
            Cook::Mobile => MOBILE_STEP,
        }
    }

    /// A cell's tile at `cook`'s spacing, cooked (`.sterrain`), read back through the runtime's check.
    pub fn cook_tile(&self, cell: CellCoord, cook: Cook) -> Result<Vec<u8>, ZoneCookError> {
        let tile = self.tile(cell)?;
        let step = Self::step(cook);
        let tile = if step == 1 { tile } else { halve(&tile) };
        let heights = self.terrain.heights;
        let cooked = TerrainTile::of(cell, tile, step, heights.min, heights.max).to_cooked()?;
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
        let tiles: Vec<(CellCoord, TileFile)> =
            self.cells().map(|cell| self.tile(cell).map(|tile| (cell, tile))).collect::<Result<_, _>>()?;
        check_seams(tiles.iter().map(|(cell, tile)| (*cell, tile)))
            .map_err(|source| ZoneCookError::Terrain { path: self.document.path.clone(), source })?;
        let heights = self.terrain.heights;
        let field = CookedTerrainField {
            spacing: SPACING,
            side: self.side,
            height_min: heights.min,
            height_max: heights.max,
            cells: tiles.iter().map(|(cell, tile)| field_cell(*cell, tile)).collect(),
        };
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

/// The ID of a zone's cell's tile.
pub fn tile_id(zone: AssetId, cell: CellCoord) -> AssetId {
    zone.sub_asset(&terrain_part(cell))
}

/// The file a cell's tile cooks to: `town.zone.ron` → `town.terrain.2.-1.sterrain`.
pub fn tile_path(relative: &Path, cell: CellCoord, extension: &str) -> PathBuf {
    relative.with_file_name(format!("{}.terrain.{}.{}.{extension}", super::stem(relative), cell.x, cell.z))
}
