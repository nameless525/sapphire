//! A terrain's tiles in the editor (M6 W14): a stroke of `sapphire_zone::terrain::edit` written into the tiles
//! a terrain document names, and the tiles a new terrain still lacks, written flat.
//!
//! **A stroke** ([`stroke`]) opens each tile of the terrain's that the brush reaches as a binary document
//! (`sapphire_document::kinds::TERRAIN_TILE`), works out the edit's writes from the tiles' bytes as they stand and
//! writes them as one step across every tile it changed ([`DocumentSet::together`]), shared edges in both. A
//! tile's layout refuses a write the format can't hold, so a stroke that would is refused whole. The terrain's
//! tiles keep one history with it and save with it, as a foliage document's do.
//!
//! **The tile writer** ([`write_tiles`]) gives each of the terrain's cells that has no tile one, flat at a height on
//! one layer, beside the document (`hills.terrain.ron` → `hills.<x>.<z>.tile`) with a `TerrainTile(())` sidecar, and
//! names it in the document's `tiles`: one step of undo. A new tile's edges and corners are its neighbours' where
//! it has any (`edit::meet_neighbours`), so a terrain widened by a row of cells keeps its seams. A tile is written
//! as it's made, and undo leaves the file, new: the writer takes it up again when run with the same height and
//! layer and its neighbours as they were, and refuses it otherwise (move it, or run it so), looking at every cell's
//! place before it makes any file, so a refusal leaves none. A new tile's edges are its neighbours', but the row in
//! is the writer's flat ground: beside sculpted ground that is a one-sample step, which a `Smooth` along the seam
//! takes out. It sets the document's whole `tiles` list, each entry
//! spelled whole (`stand_in: None` too), so a list laid out by hand is laid out again. The grid comes from the open
//! zone naming the terrain.
//!
//! **A layer** a stroke paints or the writer lays is held to the terrain's own layer table, open or on disk
//! (refused by its field, `edit` or `layer`); a table that can't be read holds it to the most a table may have.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use sapphire_assets::AssetId;
use sapphire_document::kinds::TERRAIN_TILE;
use sapphire_document::{Document, DocumentSet, PropertyPath};
use sapphire_zone::ZoneDocument;
use sapphire_zone::grid::{CellCoord, Grid};
use sapphire_zone::terrain::edit::{self, Brush, Edit};
use sapphire_zone::terrain::{TerrainDocument, TerrainLayersDocument, TerrainTileEntry, TileFile};

/// What the tile writer is in the history.
pub const WRITE_LABEL: &str = "write terrain tiles";

/// The file a cell's new tile is made at: beside `terrain`, `hills.terrain.ron` → `hills.2.-1.tile`.
#[must_use]
pub fn tile_path(terrain: &Path, cell: CellCoord) -> PathBuf {
    let name = terrain.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    let stem = name.strip_suffix(sapphire_zone::terrain::TERRAIN_SUFFIX).unwrap_or(name);
    terrain.with_file_name(format!(
        "{stem}.{}.{}{}",
        cell.x,
        cell.z,
        sapphire_zone::terrain::tile::TILE_SUFFIX
    ))
}

/// The terrain document `terrain` as it reads now, cells without tiles and all.
fn read(documents: &DocumentSet, terrain: AssetId) -> Result<TerrainDocument, String> {
    let document = documents.get::<TerrainDocument>(terrain).ok_or("no terrain document is open")?;
    document.value().cloned().ok_or_else(|| "the terrain document doesn't read now".to_owned())
}

/// The tile with sidecar ID `id`, opened if it isn't open.
fn open_tile(documents: &mut DocumentSet, id: AssetId) -> Result<AssetId, String> {
    if documents.binary(id).is_some() {
        return Ok(id);
    }
    let path = documents.find(id).ok_or_else(|| format!("the tile {id} isn't under the editor's roots"))?;
    let opened = documents.open_binary(&path, &TERRAIN_TILE).map_err(|error| error.to_string())?;
    if opened != id {
        return Err(format!("{} is {opened}, not the tile {id}", path.display()));
    }
    Ok(id)
}

/// The tile `id` as its document holds it, read.
fn tile_of(documents: &DocumentSet, id: AssetId) -> Result<TileFile, String> {
    let document = documents.binary(id).ok_or_else(|| format!("the tile {id} isn't open"))?;
    TileFile::read(document.bytes()).map_err(|error| format!("the tile {id}: {error}"))
}

/// What a stroke wrote into a terrain's tiles: each changed tile's runs, by its cell, at offsets into its file, and
/// the tiles' side (M6 W14b: what a game playing the zone takes live, [`crate::link::Link::push_terrain`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stroked {
    pub side: u32,
    pub tiles: Vec<(CellCoord, Vec<edit::Write>)>,
}

/// Strokes `edit` with `brush` over the tiles of the terrain document `terrain` (open in `documents`): one step of
/// undo across every tile it changed (see the [module docs](self)). Refused, with nothing changed, for a brush or
/// an edit that can't be (by its field), a terrain that doesn't read or has no tiles, or a tile that doesn't read.
/// Returns what it wrote, a tile it changed at a time.
pub fn stroke(
    documents: &mut DocumentSet,
    terrain: AssetId,
    edit: Edit,
    brush: &Brush,
) -> Result<Stroked, String> {
    let document = read(documents, terrain)?;
    brush.check().map_err(|error| error.to_string())?;
    edit.check(document.heights).map_err(|error| error.to_string())?;
    if let Edit::Paint(layer) = edit {
        check_layer(documents, &document, layer, "edit")?;
    }
    let reached = reached(documents, terrain, &document, |side| brush.cells(side))?;
    let writes =
        edit::stroke(&reached.tiles, document.heights, edit, brush).map_err(|error| error.to_string())?;
    reached.write(documents, edit.label(), writes)
}

/// Strokes the cover of terrain document `terrain` (open in `documents`) under the foliage stroke `stroke`, each
/// sample taking what `cover` makes of the one it has at its `[x, z]` (M6 G8, [`edit::stroke_cover`]): one step of
/// undo named `label`, refused as [`stroke`] refuses. Returns what it wrote, a tile it changed at a time.
pub fn stroke_cover(
    documents: &mut DocumentSet,
    terrain: AssetId,
    label: &str,
    stroke: &sapphire_zone::foliage::edit::Stroke,
    cover: impl Fn([f32; 2], [u8; 2]) -> [u8; 2],
) -> Result<Stroked, String> {
    stroke.check()?;
    let document = read(documents, terrain)?;
    let reached = reached(documents, terrain, &document, |side| edit::cells_under(stroke, side))?;
    let writes = edit::stroke_cover(&reached.tiles, stroke, cover).map_err(|error| error.to_string())?;
    reached.write(documents, label, writes)
}

/// The tiles a stroke reaches, open, and what each held as it began.
struct Reached {
    side: u32,
    tiles: BTreeMap<CellCoord, TileFile>,
    ids: BTreeMap<CellCoord, AssetId>,
}

/// Opens the tiles of terrain `document` at the cells `cells` gives for their side, those it names.
fn reached(
    documents: &mut DocumentSet,
    terrain: AssetId,
    document: &TerrainDocument,
    cells: impl FnOnce(u32) -> Vec<CellCoord>,
) -> Result<Reached, String> {
    let named: BTreeMap<CellCoord, AssetId> = document.tiles_by_cell().into_iter().collect();
    if named.is_empty() {
        return Err("the terrain names no tiles yet: write them first".to_owned());
    }
    // Standalone documents have no grid. Prefer an open tile, falling back to a readable
    // file without opening an unrelated tile as a document.
    let side = if let Ok(grid) = grid_of(documents, terrain) {
        document.check_grid(grid).map_err(|error| error.to_string())?
    } else {
        named
            .values()
            .find_map(|&id| TileFile::read(documents.binary(id)?.bytes()).ok())
            .or_else(|| {
                named.values().find_map(|&id| {
                    let path = documents.sidecars().source_of(id)?;
                    TileFile::read(&std::fs::read(path).ok()?).ok()
                })
            })
            .ok_or("the terrain has no readable tile to determine its size")?
            .side
    };
    let mut reached = Reached { side, tiles: BTreeMap::new(), ids: BTreeMap::new() };
    for cell in cells(side) {
        let Some(&id) = named.get(&cell) else { continue };
        open_tile(documents, id)?;
        let tile = tile_of(documents, id)?;
        if tile.side != side {
            return Err(format!(
                "cell ({}, {})'s tile has {} samples a side, expected {side}",
                cell.x, cell.z, tile.side
            ));
        }
        reached.tiles.insert(cell, tile);
        reached.ids.insert(cell, id);
    }
    Ok(reached)
}

impl Reached {
    /// Writes a stroke's `writes` into the tiles as one step of undo named `label`.
    fn write(
        self,
        documents: &mut DocumentSet,
        label: &str,
        writes: Vec<(CellCoord, Vec<edit::Write>)>,
    ) -> Result<Stroked, String> {
        let Self { side, ids, .. } = self;
        documents.together(label, |set| {
            for (cell, writes) in &writes {
                let tile = set.edit_binary(ids[cell]).ok_or("a tile went as it was stroked")?;
                let writes: Vec<(usize, Vec<u8>)> =
                    writes.iter().map(|write| (write.at, write.bytes.clone())).collect();
                tile.write_all(label, &writes)
                    .map_err(|error| format!("cell ({}, {}): {error}", cell.x, cell.z))?;
            }
            Ok::<(), String>(())
        })?;
        Ok(Stroked { side, tiles: writes })
    }
}

/// Writes a tile for each cell of the terrain document `terrain` (open in `documents`) that has none, flat at
/// `height` metres on layer `layer`, and names them in its `tiles` (see the [module docs](self)). The zone naming
/// the terrain must be open, for its grid. Refused, with nothing changed, for a height outside the terrain's range,
/// a layer past the table's most, a terrain with every tile, or a file at a new tile's place that isn't a new tile
/// of its own. Returns how many it wrote.
pub fn write_tiles(
    documents: &mut DocumentSet,
    terrain: AssetId,
    height: f32,
    layer: u8,
) -> Result<usize, String> {
    let document = read(documents, terrain)?;
    let grid = grid_of(documents, terrain)?;
    let path = documents.path(terrain).ok_or("the terrain document has no file")?.to_owned();
    let missing = document.cells_without_tiles();
    if missing.is_empty() {
        return Err("every cell of the terrain has its tile".to_owned());
    }
    document.check_grid(grid).map_err(|error| error.to_string())?;
    let fresh = edit::new_tile(grid, document.heights, height, layer).map_err(|error| error.to_string())?;
    check_layer(documents, &document, layer, "layer")?;
    // A tile already named that isn't of this grid's side would refuse the cook: say so before writing any.
    if let Some(&(cell, id)) = document.tiles_by_cell().first() {
        open_tile(documents, id)?;
        let side = tile_of(documents, id)?.side;
        let fresh_side = TileFile::read(&fresh).map_err(|error| error.to_string())?.side;
        if side != fresh_side {
            return Err(format!(
                "cell ({}, {})'s tile is {side} samples a side, and a {} m cell's is {fresh_side}",
                cell.x, cell.z, grid.cell_size
            ));
        }
    }
    // Each new tile meets the tiles about it that exist, as they stand: a sculpted neighbour's edge is its edge.
    let named: BTreeMap<CellCoord, AssetId> = document.tiles_by_cell().into_iter().collect();
    let mut beside = BTreeMap::new();
    for cell in &missing {
        for (dx, dz) in (-1..=1).flat_map(|dz| (-1..=1).map(move |dx| (dx, dz))) {
            let near = CellCoord { x: cell.x + dx, z: cell.z + dz };
            if let (Some(&id), false) = (named.get(&near), beside.contains_key(&near)) {
                open_tile(documents, id)?;
                beside.insert(near, tile_of(documents, id)?);
            }
        }
    }
    let flat = TileFile::read(&fresh).map_err(|error| error.to_string())?;
    let mut made = Vec::with_capacity(missing.len());
    for cell in missing {
        let mut tile = flat.clone();
        edit::meet_neighbours(&mut tile, cell, &beside).map_err(|error| error.to_string())?;
        made.push((cell, tile.to_bytes()));
    }
    // Every cell's place is looked at before any file is made, so a refusal leaves none behind.
    let mut placed = Vec::with_capacity(made.len());
    for (cell, bytes) in made {
        let at = tile_path(&path, cell);
        let left = match left_at(documents, &at, &document)? {
            Some(id) if documents.binary(id).is_some_and(|tile| tile.bytes() == bytes) => Some(id),
            Some(_) => {
                return Err(format!(
                    "{} holds a tile already, not the one this would write: move it, or run the writer as it was \
                     run, with the same height and layer and its neighbours as they were",
                    at.display()
                ));
            }
            None => None,
        };
        placed.push((cell, at, bytes, left));
    }
    let written = placed.len();
    documents.together(WRITE_LABEL, |set| {
        let mut entries = document.tiles.clone();
        for (cell, at, bytes, left) in placed {
            let id = match left {
                Some(id) => id,
                None => set.create_binary(&at, bytes, &TERRAIN_TILE).map_err(|error| error.to_string())?,
            };
            entries.push(TerrainTileEntry { cell: [cell.x, cell.z], tile: id, stand_in: None });
        }
        let text = set.edit(terrain).ok_or("the terrain document went as its tiles were written")?;
        let tiles: PropertyPath = "tiles".parse().map_err(|error| format!("{error:?}"))?;
        text.set_ron(WRITE_LABEL, &tiles, &entries_ron(&entries)).map_err(|error| error.to_string())?;
        Ok::<(), String>(())
    })?;
    Ok(written)
}

/// Refuses `layer`, by `field`, at or past the length of the layer table `document` names, read from its open
/// document or its file; a table that can't be read refuses nothing here (the most a table may hold was checked).
fn check_layer(
    documents: &mut DocumentSet,
    document: &TerrainDocument,
    layer: u8,
    field: &str,
) -> Result<(), String> {
    let count = match documents.get::<TerrainLayersDocument>(document.layers) {
        Some(open) => open.value().map(|table| table.layers.len()),
        None => documents
            .find(document.layers)
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| TerrainLayersDocument::from_ron(&text).ok())
            .map(|table| table.layers.len()),
    };
    match count {
        Some(count) if usize::from(layer) >= count => {
            Err(format!("`{field}`: layer {layer} is past the terrain's layer table, which has {count}"))
        }
        _ => Ok(()),
    }
}

/// The bytes of the open tile of terrain `terrain` at `cell`, as its document holds them: its source file (M6 W14b).
#[must_use]
pub fn tile_bytes(documents: &DocumentSet, terrain: AssetId, cell: CellCoord) -> Option<&[u8]> {
    let id = read(documents, terrain).ok()?.tiles_by_cell().into_iter().find(|(at, _)| *at == cell)?.1;
    documents.binary(id).map(|document| document.bytes())
}

/// An open tile of a zone's terrain, as the viewport lays it on the zone pane's stage (M6 W14c): its cell, its
/// document's revision and its bytes, the source file's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenTile<'a> {
    pub cell: [i32; 2],
    pub revision: u64,
    pub bytes: &'a [u8],
}

/// Each open tile of terrain `terrain`, by its document's last text that read, in its cells' order: none while it
/// isn't open. What the editor holds of the terrain beyond the cook: a stroke's tiles are opened as it reaches them.
#[must_use]
pub fn open_tiles_shown(documents: &DocumentSet, terrain: AssetId) -> Vec<OpenTile<'_>> {
    let Some(document) = documents.get::<TerrainDocument>(terrain).and_then(Document::last_good) else {
        return Vec::new();
    };
    let tiles = document.tiles_by_cell().into_iter().filter_map(|(cell, id)| {
        let tile = documents.binary(id)?;
        Some(OpenTile { cell: [cell.x, cell.z], revision: tile.revision(), bytes: tile.bytes() })
    });
    tiles.collect()
}

/// The tiles of terrain `terrain` at `cells` whole, each its body from the header's end in runs ([`whole_runs`]), as
/// their documents hold them now (M6 W14b: what makes a game's live copy of a tile the editor's again, at a stroke's
/// first dab on it and after a cancel, an undo or a redo). A cell with no open tile that reads is passed over.
#[must_use]
pub fn whole_tiles(
    documents: &DocumentSet,
    terrain: AssetId,
    cells: impl IntoIterator<Item = CellCoord>,
) -> Stroked {
    let mut whole = Stroked::default();
    for cell in cells {
        let Some(bytes) = tile_bytes(documents, terrain, cell) else { continue };
        let Ok(tile) = TileFile::read(bytes) else { continue };
        whole.side = tile.side;
        whole.tiles.push((cell, whole_runs(bytes)));
    }
    whole
}

/// The most bytes a run of a whole tile carries: a quarter of a live-link frame, a multiple of 4.
pub const WHOLE_RUN: usize = sapphire_livelink::protocol::MAX_FRAME / 4;
const _: () = assert!(WHOLE_RUN.is_multiple_of(4), "a whole tile's cuts split no sample");

/// A tile file's body, from the header's end, as runs of at most [`WHOLE_RUN`] bytes in order (M6 W14b): a frame
/// carries each, so a tile of any side goes whole (12.6 MB at 1,025 samples a side). Each cut lies a multiple of 4
/// bytes from the header's end, as the 4-byte channels (control and tint) start, and every sample is 2 or 4 bytes,
/// so no cut splits a sample, and none splits a control or tint sample a run's check reads. A tile past about 295
/// samples a side (its body over one run) goes over several pushes, so a game may draw it part-new for a few frames.
#[must_use]
pub fn whole_runs(bytes: &[u8]) -> Vec<edit::Write> {
    let from = sapphire_zone::terrain::tile::HEADER_LEN;
    let body = bytes.get(from..).unwrap_or_default();
    (body.chunks(WHOLE_RUN).enumerate())
        .map(|(at, run)| edit::Write { at: from + at * WHOLE_RUN, bytes: run.to_vec() })
        .collect()
}

/// The open zone document naming the terrain `terrain`, if one is open (M6 W14b: the zone a live push is of).
#[must_use]
pub fn zone_naming(documents: &DocumentSet, terrain: AssetId) -> Option<AssetId> {
    zones_naming(documents, terrain).next()
}

/// More than one open zone can share this terrain.
pub(crate) fn zones_naming(documents: &DocumentSet, terrain: AssetId) -> impl Iterator<Item = AssetId> + '_ {
    documents.ids().filter(move |&id| {
        documents
            .get::<ZoneDocument>(id)
            .and_then(Document::last_good)
            .is_some_and(|zone| zone.terrain == Some(terrain))
    })
}

/// The grid of the open zone naming the terrain `terrain`.
fn grid_of(documents: &DocumentSet, terrain: AssetId) -> Result<Grid, String> {
    documents
        .ids()
        .find_map(|id| {
            let zone = documents.get::<ZoneDocument>(id).and_then(Document::last_good)?;
            (zone.terrain == Some(terrain)).then_some(zone.grid)
        })
        .ok_or_else(|| {
            "open the zone that names this terrain first: its grid gives the tiles' size".to_owned()
        })
}

/// The tile at `path` that `document` doesn't name, if one is there, opened if it isn't open: a new tile is written
/// as the writer makes it, so an undo or a session ended unsaved leaves its file.
fn left_at(
    documents: &mut DocumentSet,
    path: &Path,
    document: &TerrainDocument,
) -> Result<Option<AssetId>, String> {
    let open = documents.ids().find(|id| documents.path(*id) == Some(path));
    let id = match open {
        Some(id) => id,
        None if std::fs::symlink_metadata(path).is_err() => {
            // A sidecar with no tile would refuse the tile's making inside the step, after other cells' files
            // were made: refused here, before any is.
            let sidecar = sapphire_document::identity::sidecar_path(path);
            if std::fs::symlink_metadata(&sidecar).is_ok() {
                return Err(format!(
                    "{} has a sidecar but no tile: put its tile back, or move the sidecar",
                    path.display()
                ));
            }
            return Ok(None);
        }
        None => documents.open_binary(path, &TERRAIN_TILE).map_err(|error| error.to_string())?,
    };
    if documents.binary(id).is_none() || document.tiles.iter().any(|entry| entry.tile == id) {
        return Err(format!("{} is another tile of the terrain's, or not a tile", path.display()));
    }
    Ok(Some(id))
}

/// A document's `tiles`, as its text writes them: every field spelled, `stand_in` too, since a value is built by
/// reflection, which knows no serde default.
fn entries_ron(entries: &[TerrainTileEntry]) -> String {
    let each: Vec<String> = entries
        .iter()
        .map(|entry| {
            let stand_in = entry.stand_in.map_or_else(|| "None".to_owned(), |id| format!("Some(\"{id}\")"));
            format!(
                "(cell: ({}, {}), tile: \"{}\", stand_in: {stand_in})",
                entry.cell[0], entry.cell[1], entry.tile
            )
        })
        .collect();
    format!("[{}]", each.join(", "))
}

/// The open tiles terrain document `id` names, by its last text that read: none for any other document. They keep
/// one history with it and save with it, as a foliage document's tiles do.
#[must_use]
pub fn open_tiles(documents: &DocumentSet, id: AssetId) -> Vec<AssetId> {
    let Some(document) = documents.get::<TerrainDocument>(id).and_then(Document::last_good) else {
        return Vec::new();
    };
    let named = document.tiles.iter().map(|entry| entry.tile);
    named.filter(|tile| documents.binary(*tile).is_some()).collect()
}
