//! The foliage pane's working parts (M6 G7): what the last cook made of a foliage document, a cell's plan drawn
//! from its cooked scatter set, and a stroke written over the document's tiles.
//!
//! **What the cook made.** A foliage document's plants are its zone's: the pane finds, among the cook's zones,
//! the one whose cooked foliage names the document's sidecar ID ([`CookedFoliage::find`]), and reads each cell's
//! `.sscatter` from the packs by its ID, as a device would. So the plan shows what a cook made, never a guess of
//! the editor's: a stroke or a rule's edit shows once it's saved and cooked.
//!
//! **The plan** ([`plan`]) is a cell seen from above, drawn on the CPU as `--capture` draws: the layers' outlines,
//! each plant a dot in its kind's colour, sized by its scale. The same bytes for the same set and document,
//! so a test draws it from the set it reads back and holds the pane to it.
//!
//! **Its grass** ([`CookedFoliage::grass`], M6 G8): no set holds grass, which a zone places about its camera, so the
//! plan places the cell's as a zone would, chunk by chunk with `place_grass_chunk`, on the field and the cover of the
//! cook's terrain, off the plants of its sets. A meadow's clumps are too many for dots: the plan draws one in
//! [`GRASS_SHARE`], picked by the clump's stable ID, so thin grass reads thin and the same clumps show every time.
//!
//! **A stroke** ([`stroke`]) is one step of undo across the document and every tile it touched: a tile it reaches
//! that the document names is opened and painted ([`sapphire_zone::foliage::edit::paint_for`], which claims again
//! a slot of a kind the document no longer has); one it doesn't is made beside the document, every kind as the
//! rules place, and named in its `strokes`. A cell a stroke changes nothing in gets no tile, and a stroke that would
//! make more than [`MAX_NEW_TILES`] is refused before anything is written. A new tile's file is written as the
//! stroke makes it, so one that undo, a refusal part way or an unsaved session leaves behind is taken up again by
//! the next stroke there: only a file that is still new and that no open foliage document names, so a tile of
//! another document under the same name is never painted over; past one, the new tile takes a free name
//! (`grove.2.-1.2.foliagetile`). Opening a tile file that has no `.meta` writes one, which undo leaves.
//!
//! **A stroke of grass** ([`stroke_grass`], M6 G8) writes the terrain's cover, which is what says where grass grows:
//! a tile of the document's thins the plants a cook places, and no cook places grass. The stroke's density is the
//! cover's, on the layer the kind's grass grows on ([`stroked_into`], [`cover_layer`]), one step of undo across the
//! terrain's tiles. Cover is a layer's, not a kind's, so every grass rule growing on that layer follows it.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use sapphire_assets::{AssetId, AssetKind};
use sapphire_document::kinds::FOLIAGE_TILE;
use sapphire_document::{Document, DocumentSet, PropertyPath};
use sapphire_math::Mat4;
use sapphire_serialize::cooked::AlignedVec;
use sapphire_stage::scene::LaidOut;
use sapphire_zone::foliage::edit::{self, Stroke};
use sapphire_zone::foliage::{
    ArchivedScatterSet, CHUNK_SIZE, FoliageModel, MAX_CELLS, Placed, Region, ScatterInstance, StrokeTile,
    StrokeTileEntry, Surroundings, TileCover, chunk_region, grass_reach, place_grass_chunk,
};
use sapphire_zone::grid::{CellCoord, Grid};
use sapphire_zone::terrain::{TerrainTile, edit as zone_edit};
use sapphire_zone::{ArchivedZone, Foliage, FoliageDocument, ScatterSet, Zone};

use crate::cooked::Cook;
use crate::terrain::{self, Stroked};

/// A plan's side, in pixels, at most.
pub const PLAN_SIZE: u32 = 256;

/// What a cook made of a foliage document: the zone naming it, its grid, and each cell's set by ID, then, for a
/// document with grass, each other cell of the zone's terrain, which holds no set and may hold grass (M6 G8).
#[derive(Clone, Debug, PartialEq)]
pub struct CookedFoliage {
    pub foliage: AssetId,
    pub zone: AssetId,
    pub grid: Grid,
    pub cells: Vec<(CellCoord, Option<AssetId>)>,
}

/// The zone `zone`'s bytes, which a cook holds.
fn zone_bytes(cook: &Cook, zone: AssetId) -> Result<AlignedVec, String> {
    cook.read_zone(zone)?.ok_or_else(|| format!("the cook has no zone {zone}"))
}

/// The cooked zone `zone` in `bytes`.
fn read_zone(zone: AssetId, bytes: &[u8]) -> Result<&ArchivedZone, String> {
    Zone::read(bytes).map_err(|error| format!("zone {zone}: {error}"))
}

impl CookedFoliage {
    /// The cooked zone naming the foliage document `foliage`, if the cook has one: the first by ID.
    pub fn find(cook: &Cook, foliage: AssetId) -> Result<Option<Self>, String> {
        for zone in cook.of_kind(AssetKind::Zone) {
            let Some(bytes) = cook.read_zone(zone)? else { continue };
            let read = Zone::read(&bytes).map_err(|error| format!("zone {zone}: {error}"))?;
            let Some(named) = read.presentation.foliage.as_ref().filter(|named| named.foliage == foliage)
            else {
                continue;
            };
            let mut cells: Vec<(CellCoord, Option<AssetId>)> = named
                .cells
                .iter()
                .map(|cell| {
                    let [x, z] = cell.coord.each_ref().map(|value| value.to_native());
                    (CellCoord { x, z }, Some(cell.scatter))
                })
                .collect();
            if let Some(terrain) = read.presentation.terrain.as_ref()
                && let Some(bytes) = cook.read(foliage)?
                && Foliage::read(&bytes).is_ok_and(|cooked| !cooked.grass.is_empty())
            {
                let planned: BTreeSet<CellCoord> = cells.iter().map(|(cell, _)| *cell).collect();
                let grown = terrain.cells.iter().map(|cell| {
                    let [x, z] = cell.coord.each_ref().map(|value| value.to_native());
                    CellCoord { x, z }
                });
                cells.extend(grown.filter(|cell| !planned.contains(cell)).map(|cell| (cell, None)));
            }
            return Ok(Some(Self { foliage, zone, grid: read.presentation.grid(), cells }));
        }
        Ok(None)
    }

    /// The cell to show of it: `picked` while the cook has it, else the first. A pick outlives the document it was
    /// made on and the cook that placed it, and neither the next document's cells nor the next cook's need hold it.
    pub fn cell_shown(&self, picked: Option<CellCoord>) -> Result<CellCoord, String> {
        picked
            .filter(|picked| self.cells.iter().any(|(cell, _)| cell == picked))
            .or_else(|| self.cells.first().map(|(cell, _)| *cell))
            .ok_or_else(|| "the cook places no cell of it".to_owned())
    }

    /// What the cook's zone draws in `cell` besides its plants (M6 G2c, the viewport's preview): the cell's
    /// merged mesh, in the zone's space, and its instances, each placed as the stage places it, ground
    /// stand-ins included, laid out at the world's origin as an editor lays a zone out. Nothing for a cell
    /// the zone has none in.
    pub fn laid_out(&self, cook: &Cook, cell: CellCoord) -> Result<Vec<LaidOut>, String> {
        let bytes = zone_bytes(cook, self.zone)?;
        let read = read_zone(self.zone, &bytes)?;
        let presentation = &read.presentation;
        let Some(place) = presentation.cell_at(cell) else { return Ok(Vec::new()) };
        let contents = &place.contents;
        let merged = contents.mesh.as_ref().map(|mesh| LaidOut { mesh: *mesh, transform: Mat4::IDENTITY });
        // The streamer's own ranges and transforms (`streaming::place_item`), so the two can't drift.
        let instances = (presentation.instances.get(contents.instances()))
            .ok_or_else(|| format!("zone {}: cell ({}, {})'s instances", self.zone, cell.x, cell.z))?;
        let placed =
            instances.iter().map(|instance| LaidOut { mesh: instance.mesh, transform: instance.transform() });
        Ok(merged.into_iter().chain(placed).collect())
    }

    /// The grass of `cell`, every clump a zone's ring places whose root is in it (M6 G8): `place_grass_chunk`'s over
    /// each chunk meeting the cell, on the cooked zone's terrain and its tiles' cover, off its splines and water and
    /// the plants of the cook's sets, from the document the cook holds. None for a document without grass. Why it
    /// can't be placed, for a zone with no terrain or a cook without the cell's tile.
    pub fn grass(&self, cook: &Cook, cell: CellCoord) -> Result<Vec<Placed>, String> {
        let bytes =
            cook.read(self.foliage)?.ok_or_else(|| format!("the cook has no foliage {}", self.foliage))?;
        let cooked = Foliage::read(&bytes).map_err(|error| format!("foliage {}: {error}", self.foliage))?;
        let Some(foliage) = FoliageDocument::of_grass(&cooked.grass).map_err(|error| error.to_string())?
        else {
            return Ok(Vec::new());
        };
        let bytes = zone_bytes(cook, self.zone)?;
        let zone = read_zone(self.zone, &bytes)?;
        let (Some(field), Some(terrain)) =
            (zone.simulation.terrain.as_ref(), zone.presentation.terrain.as_ref())
        else {
            return Err("grass grows on terrain alone, and the zone has none".to_owned());
        };
        let chunks = |from: i32| {
            let start = (from as f32 * self.grid.cell_size / CHUNK_SIZE).floor() as i32;
            start..((from + 1) as f32 * self.grid.cell_size / CHUNK_SIZE).ceil() as i32
        };
        let chunks: Vec<[i32; 2]> =
            chunks(cell.z).flat_map(|z| chunks(cell.x).map(move |x| [x, z])).collect();
        let over = |cells: &mut Vec<CellCoord>, region: Region| {
            let [low, high] = [region.min, region.max].map(|[x, z]| self.grid.cell_of([x, 0.0, z]));
            for (x, z) in (low.x..=high.x).flat_map(|x| (low.z..=high.z).map(move |z| (x, z))) {
                let coord = CellCoord { x, z };
                if !cells.contains(&coord) {
                    cells.push(coord);
                }
            }
        };
        let (mut ground, mut about) = (Vec::new(), Vec::new());
        let reach = grass_reach(&foliage);
        for chunk in &chunks {
            over(&mut ground, chunk_region(*chunk));
            if reach > 0.0 {
                over(&mut about, chunk_region(*chunk).grown(reach));
            }
        }
        let mut tiles = Vec::new();
        for entry in terrain.cells.iter() {
            let [x, z] = entry.coord.each_ref().map(|value| value.to_native());
            if ground.contains(&CellCoord { x, z }) {
                let tile = cook.read(entry.tile)?;
                tiles.push(tile.ok_or_else(|| format!("cell ({x}, {z})'s terrain has no cook"))?);
            }
        }
        let tiles: Vec<_> = (tiles.iter())
            .map(|bytes| TerrainTile::read(bytes).map_err(|error| format!("a terrain tile: {error}")))
            .collect::<Result<_, _>>()?;
        let cover = TileCover::new(self.grid.cell_size, tiles);
        let around = Surroundings::of_cooked(zone).map_err(|error| error.to_string())?;
        // What its rules placed about the cell, which grass that keeps off a kind reads.
        let mut near = Vec::new();
        for (at, _) in self.cells.iter().filter(|(at, set)| set.is_some() && about.contains(at)) {
            let bytes = self.read_set(cook, *at)?;
            let set = ScatterSet::read(&bytes).map_err(|error| error.to_string())?;
            near.extend(plants(set).map(|(kind, instance)| Placed { kind, id: 0, instance }));
        }
        let (mut placed, mut clumps) = (Vec::new(), Vec::new());
        for chunk in chunks {
            // All of the grass: the pane has no tier, whose density (M6 G11) would thin it.
            place_grass_chunk(&foliage, field, &cover, &around, chunk, 1.0, &near, &mut clumps);
            placed.extend(clumps.iter().filter(|clump| self.grid.cell_of(clump.instance.position) == cell));
        }
        Ok(placed)
    }

    /// The set of `cell` as the cook made it, read and checked: one with no plant for a cell of the terrain the
    /// cook plans no set for.
    pub fn read_set(&self, cook: &Cook, cell: CellCoord) -> Result<AlignedVec, String> {
        let id = self
            .cells
            .iter()
            .find(|(at, _)| *at == cell)
            .map(|(_, id)| *id)
            .ok_or_else(|| format!("the cook has no set for cell ({}, {})", cell.x, cell.z))?;
        let Some(id) = id else {
            let empty = ScatterSet::from_placed([cell.x, cell.z], Vec::new());
            return empty.to_cooked().map_err(|error| error.to_string());
        };
        let bytes = cook.read(id)?.ok_or_else(|| format!("the cook has no set {id}"))?;
        ScatterSet::read(&bytes).map_err(|error| format!("cell ({}, {})'s set: {error}", cell.x, cell.z))?;
        Ok(bytes)
    }
}

/// Each plant of `set` with its kind's index, run by run.
fn plants(set: &ArchivedScatterSet) -> impl Iterator<Item = (u32, ScatterInstance)> + '_ {
    set.runs.iter().flat_map(move |run| {
        let first = run.first_chunk.to_native() as usize;
        let chunks = &set.chunks[first..first + run.chunk_count.to_native() as usize];
        let indices = chunks.iter().flat_map(|chunk| {
            let start = chunk.first.to_native() as usize;
            start..start + chunk.count.to_native() as usize
        });
        indices.map(|index| (run.kind.to_native(), set.instance(index)))
    })
}

/// The cell the foliage pane shows, as the viewport draws it in 3D (M6 G2c, G7's preview through G2a's
/// field): the zone's pack, its cell's set as the cook made it, and what else the zone draws there.
#[derive(Debug)]
pub struct FoliagePreview {
    /// The foliage document, whose cooked kinds the field draws.
    pub foliage: AssetId,
    /// The pack holding its zone, which the viewport's stage mounts.
    pub pack: String,
    pub cell: CellCoord,
    pub cell_size: f32,
    /// The cell's `.sscatter`, read and checked.
    pub set: AlignedVec,
    /// Its grass, as the plan places it ([`CookedFoliage::grass`], M6 G8).
    pub grass: std::sync::Arc<[Placed]>,
    /// Why it shows none of the cell's grass, for a document with grass whose cell it can't be placed on.
    pub bare: Option<String>,
    /// The zone's own meshes in the cell: its ground, its placements merged and its instances.
    pub laid: Vec<LaidOut>,
    /// The cook generation when it was read, including external publications.
    pub landed: u64,
}

/// A plan: RGBA, row by row from the cell's −Z edge, `size` a side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub size: u32,
    pub rgba: Vec<u8>,
}

/// The ground's colour, and the layers' outlines'.
const GROUND: [u8; 3] = [34, 40, 36];
const OUTLINE: [u8; 3] = [150, 160, 150];

/// Each kind's colour, by its place in the document.
const KIND_COLOURS: [[u8; 3]; 8] = [
    [96, 200, 120],
    [230, 190, 90],
    [120, 170, 240],
    [235, 120, 150],
    [180, 130, 230],
    [90, 210, 210],
    [240, 150, 90],
    [200, 220, 110],
];

/// The colour a kind's plants are drawn in.
#[must_use]
pub fn kind_colour(kind: usize) -> [u8; 3] {
    KIND_COLOURS[kind % KIND_COLOURS.len()]
}

/// Of a cell's grass, the plan draws one clump in this many: those whose stable ID it divides.
pub const GRASS_SHARE: u64 = 8;

/// Cell `cell` on `grid` from above, `size` pixels a side: `foliage`'s layers' outlines, one clump of `grass` in
/// [`GRASS_SHARE`] a pixel in its kind's colour, and over them each plant of `set` a dot in its kind's colour, a
/// tree's three pixels across at scale 1 and ground cover's one, by its scale.
#[must_use]
pub fn plan(
    set: &ArchivedScatterSet,
    grass: &[Placed],
    foliage: &FoliageDocument,
    grid: Grid,
    cell: CellCoord,
    size: u32,
) -> Plan {
    let side = size as usize;
    let mut rgba = Vec::with_capacity(side * side * 4);
    for _ in 0..side * side {
        rgba.extend_from_slice(&[GROUND[0], GROUND[1], GROUND[2], 255]);
    }
    let per_metre = size as f32 / grid.cell_size;
    let origin = [cell.x as f32 * grid.cell_size, cell.z as f32 * grid.cell_size];
    let pixel = |x: f32, z: f32| [(x - origin[0]) * per_metre, (z - origin[1]) * per_metre];
    let mut put = |x: i64, y: i64, colour: [u8; 3]| {
        if (0..side as i64).contains(&x) && (0..side as i64).contains(&y) {
            let at = (y as usize * side + x as usize) * 4;
            rgba[at..at + 3].copy_from_slice(&colour);
        }
    };
    for layer in &foliage.layers {
        for outline in &layer.outlines {
            for (index, &[x0, z0]) in outline.iter().enumerate() {
                let [x1, z1] = outline[(index + 1) % outline.len()];
                let (from, to) = (pixel(x0, z0), pixel(x1, z1));
                let steps = (to[0] - from[0]).abs().max((to[1] - from[1]).abs()).ceil().min(4096.0) as i64;
                for step in 0..=steps {
                    let t = if steps == 0 { 0.0 } else { step as f32 / steps as f32 };
                    let [x, y] = [from[0] + (to[0] - from[0]) * t, from[1] + (to[1] - from[1]) * t];
                    put(x.floor() as i64, y.floor() as i64, OUTLINE);
                }
            }
        }
    }
    for clump in grass.iter().filter(|clump| clump.id.is_multiple_of(GRASS_SHARE)) {
        let [x, _, z] = clump.instance.position;
        let [px, py] = pixel(x, z).map(|value| value.floor() as i64);
        put(px, py, kind_colour(clump.kind as usize));
    }
    for (kind, instance) in plants(set) {
        let kind = kind as usize;
        let colour = kind_colour(kind);
        let tree = foliage.kinds.get(kind).is_some_and(|kind| matches!(kind.model, FoliageModel::Tree(_)));
        let [x, _, z] = instance.position;
        let [px, py] = pixel(x, z).map(|value| value.floor() as i64);
        let radius = if tree { (1.5 * instance.scale()).round() as i64 } else { 0 };
        for dy in -radius..=radius {
            for dx in -radius..=radius {
                if dx * dx + dy * dy <= radius * radius {
                    put(px + dx, py + dy, colour);
                }
            }
        }
    }
    Plan { size, rgba }
}

/// The file a cell's new tile is made at: beside `foliage`, `grove.foliage.ron` → `grove.2.-1.foliagetile`.
#[must_use]
pub fn tile_path(foliage: &Path, cell: CellCoord) -> PathBuf {
    let name = foliage.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    let stem = name.strip_suffix(".foliage.ron").unwrap_or(name);
    foliage.with_file_name(format!("{stem}.{}.{}{}", cell.x, cell.z, edit::TILE_SUFFIX))
}

/// What a stroke of a kind writes (M6 G8): what places the kind says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StrokedInto {
    /// The document's own tiles, which thin what its rules place ([`stroke`]).
    Tiles,
    /// The terrain's cover, on one of these layers of the document's, by index: the ones the kind's grass grows on,
    /// in the order its grass rules name them ([`stroke_grass`]).
    Cover(Vec<u8>),
}

/// What a stroke of the kind named `kind` writes: refused for a kind `foliage` hasn't. A document never has a kind
/// that a rule and a grass rule both place, so a stroke always has one thing to write.
pub fn stroked_into(foliage: &FoliageDocument, kind: &str) -> Result<StrokedInto, String> {
    if foliage.kind_index(kind).is_none() {
        return Err(format!("`{kind}` isn't one of the document's kinds"));
    }
    let mut layers = Vec::new();
    let mut grown = foliage.grass.iter().filter(|grass| grass.kind == kind).peekable();
    let Some(first) = grown.peek().map(|grass| &grass.name) else { return Ok(StrokedInto::Tiles) };
    for name in grown.flat_map(|grass| &grass.on) {
        let index = foliage.layers.iter().position(|layer| layer.name == *name);
        let index = index.and_then(|index| u8::try_from(index).ok());
        if let Some(index) = index.filter(|index| !layers.contains(index)) {
            layers.push(index);
        }
    }
    if layers.is_empty() {
        return Err(format!("grass `{first}` grows on no layer a terrain's cover can name"));
    }
    Ok(StrokedInto::Cover(layers))
}

/// The layer of `layers` a stroke of grass paints at `at`: the first whose outlines hold the point, else the first.
#[must_use]
pub fn cover_layer(foliage: &FoliageDocument, layers: &[u8], at: [f32; 2]) -> u8 {
    let holds = |layer: &&u8| {
        let layer = foliage.layers.get(usize::from(**layer));
        layer.is_some_and(|layer| inside(&layer.outlines, at))
    };
    layers.iter().find(holds).or(layers.first()).copied().unwrap_or_default()
}

/// Whether `at` is inside `outlines`, as a rule reads a layer's: inside an odd number of them.
fn inside(outlines: &[Vec<[f32; 2]>], at: [f32; 2]) -> bool {
    let [px, pz] = at.map(f64::from);
    let mut odd = false;
    for outline in outlines {
        for (index, point) in outline.iter().enumerate() {
            let [x1, z1] = point.map(f64::from);
            let [x0, z0] = outline[(index + outline.len() - 1) % outline.len()].map(f64::from);
            if (z1 > pz) != (z0 > pz) && px < x1 + (pz - z1) * (x0 - x1) / (z0 - z1) {
                odd = !odd;
            }
        }
    }
    odd
}

/// Strokes grass over the cover of the terrain document `terrain` (open in `documents`), as `foliage`'s grass growing
/// on `layers` reads it: each sample within `stroke` takes its density, on the layer [`cover_layer`] gives, and a
/// stroke at density 0 thins only what's of `layers`, so clearing one grass leaves another's ground as it is. One
/// step of undo across the terrain's tiles; what it wrote, a tile at a time, or why it painted nothing, which isn't
/// refused: a brush's dabs pass over ground that has nothing to paint.
pub fn stroke_grass(
    documents: &mut DocumentSet,
    foliage: &FoliageDocument,
    terrain: AssetId,
    layers: &[u8],
    stroke: &Stroke,
) -> Result<(Stroked, Option<String>), String> {
    let held = Cell::new(false);
    let stroked = terrain::stroke_cover(documents, terrain, STROKE_LABEL, stroke, |at, [density, layer]| {
        held.set(true);
        match stroke.density {
            0 if layers.contains(&layer) => [0, layer],
            0 => [density, layer],
            density => [density, cover_layer(foliage, layers, at)],
        }
    })?;
    let why = stroked.tiles.is_empty().then(|| match stroke.density {
        0 if held.get() => "none of its cover is there to clear".to_owned(),
        density if held.get() => format!("the cover there is at {density} on its layer already"),
        _ if zone_edit::holds_a_sample(stroke) => "the terrain has no tile there".to_owned(),
        _ => "it's too thin to hold one of the cover's samples, which are a metre apart: widen its radius"
            .to_owned(),
    });
    Ok((stroked, why))
}

/// What a stroke is in the history.
pub const STROKE_LABEL: &str = "stroke foliage";

/// The most tiles one stroke may make: each is a file and a sidecar written as it's made, so a stroke is held to
/// these before anything is written (a 1,024 m stroke at the widest radius would meet some 45,000 cells of a 4 m
/// grid). A document may name at most [`MAX_CELLS`] tiles in all.
pub const MAX_NEW_TILES: usize = 64;

/// The most names a new tile of one cell tries, past its own, before the stroke is refused.
const MAX_NAMES: u32 = 64;

/// Strokes `stroke` of the kind named `kind` over the foliage document `foliage` (open in `documents`), whose zone
/// is on `grid`: one step of undo across the document and its tiles (see the [module docs](self)). A kind its grass
/// places is [`stroke_grass`]'s: what this would write, no cook reads. Refused, with
/// nothing changed, for a kind the document hasn't, a stroke that isn't one, or a tile that doesn't read.
pub fn stroke(
    documents: &mut DocumentSet,
    foliage: AssetId,
    grid: Grid,
    kind: &str,
    stroke: &Stroke,
) -> Result<(), String> {
    stroke.check()?;
    let document =
        documents.get::<FoliageDocument>(foliage).ok_or("no foliage document is open to stroke")?;
    let read = document.value().ok_or("the foliage document doesn't read now")?.clone();
    if read.kind_index(kind).is_none() {
        return Err(format!("`{kind}` isn't one of the document's kinds"));
    }
    let path = documents.path(foliage).ok_or("the foliage document has no file")?.to_owned();
    // A slot of a kind the document no longer has is free to claim (a fix after its review).
    let keys: Vec<u64> = read.kinds.iter().map(|kind| edit::kind_key(&kind.name)).collect();
    // The tiles it would make, counted before any is written (a fix after its second review).
    let mut new = 0;
    for cell in stroke.cells(grid) {
        if read.stroke_tile(cell).is_some() {
            continue;
        }
        let fresh = edit::new_tile(grid, cell);
        if edit::paint(&StrokeTile::read(&fresh)?, grid, kind, stroke)?.is_empty() {
            continue;
        }
        new += 1;
        if new > MAX_NEW_TILES {
            return Err(format!(
                "it would make more than {MAX_NEW_TILES} tiles: stroke less of the zone at once"
            ));
        }
    }
    if read.strokes.len() + new > MAX_CELLS {
        let named = read.strokes.len();
        return Err(format!(
            "it would make {new} tiles, and the document names {named} of the {MAX_CELLS} it may"
        ));
    }
    documents.together(STROKE_LABEL, |set| {
        let mut entries = read.strokes.clone();
        for cell in stroke.cells(grid) {
            let tile = match read.stroke_tile(cell) {
                Some(id) => open_tile(set, id)?,
                None => {
                    // A cell with no tile yet gets one only if the stroke changes something there.
                    let fresh = edit::new_tile(grid, cell);
                    let writes = edit::paint(&StrokeTile::read(&fresh)?, grid, kind, stroke)?;
                    if writes.is_empty() {
                        continue;
                    }
                    let id = match new_tile_at(set, &path, cell, &fresh)? {
                        // One a stroke made and undo, a refusal or an unsaved session left, still new.
                        (_, Some(id)) => id,
                        (at, None) => {
                            set.create_binary(&at, fresh, &FOLIAGE_TILE).map_err(|error| error.to_string())?
                        }
                    };
                    entries.push(StrokeTileEntry { cell: [cell.x, cell.z], tile: id });
                    id
                }
            };
            let document = set.edit_binary(tile).ok_or("a tile went as it was stroked")?;
            let read_tile = StrokeTile::read(document.bytes())?;
            read_tile.check_on(grid, cell)?;
            let writes: Vec<(usize, Vec<u8>)> = edit::paint_for(&read_tile, grid, kind, stroke, &keys)?
                .into_iter()
                .map(|write| (write.at, write.bytes))
                .collect();
            document.write_all(STROKE_LABEL, &writes).map_err(|error| error.to_string())?;
        }
        if entries != read.strokes {
            let ron = entries_ron(&entries);
            let text = set.edit(foliage).ok_or("the foliage document went as it was stroked")?;
            let strokes: PropertyPath = "strokes".parse().map_err(|error| format!("{error:?}"))?;
            text.set_ron(STROKE_LABEL, &strokes, &ron).map_err(|error| error.to_string())?;
        }
        Ok(())
    })
}

/// A document's `strokes`, as its text writes them.
fn entries_ron(entries: &[StrokeTileEntry]) -> String {
    let each: Vec<String> = entries
        .iter()
        .map(|entry| format!("(cell: ({}, {}), tile: \"{}\")", entry.cell[0], entry.cell[1], entry.tile))
        .collect();
    format!("[{}]", each.join(", "))
}

/// Where cell `cell`'s new tile goes, beside `foliage`, and the tile left there to take up if one is: the first of
/// the cell's names (`grove.2.-1.foliagetile`, then `grove.2.-1.2.foliagetile` and on) that holds no file, or
/// whose file is a new tile, `fresh`'s bytes, that no open foliage document names.
fn new_tile_at(
    documents: &mut DocumentSet,
    foliage: &Path,
    cell: CellCoord,
    fresh: &[u8],
) -> Result<(PathBuf, Option<AssetId>), String> {
    let first = tile_path(foliage, cell);
    for n in 1..=MAX_NAMES {
        let at = match n {
            1 => first.clone(),
            _ => first.with_extension(format!("{n}{}", edit::TILE_SUFFIX)),
        };
        let Some(id) = left_at(documents, &at)? else { return Ok((at, None)) };
        let new = documents.binary(id).is_some_and(|tile| tile.bytes() == fresh);
        if new && !named_by_any(documents, id) {
            return Ok((at, Some(id)));
        }
    }
    Err(format!("{} and {MAX_NAMES} names after it hold tiles already", first.display()))
}

/// Whether an open foliage document names tile `tile`, by its last text that read.
fn named_by_any(documents: &DocumentSet, tile: AssetId) -> bool {
    documents.ids().any(|id| {
        let foliage = documents.get::<FoliageDocument>(id).and_then(Document::last_good);
        foliage.is_some_and(|foliage| foliage.strokes.iter().any(|entry| entry.tile == tile))
    })
}

/// The tile at `path` that the document doesn't name, if one is there, opened if it isn't open: a new tile is
/// written when a stroke makes it, so undo, a stroke refused part way or a session ended unsaved leaves its file.
fn left_at(documents: &mut DocumentSet, path: &Path) -> Result<Option<AssetId>, String> {
    if let Some(id) = documents.ids().find(|id| documents.path(*id) == Some(path)) {
        return documents
            .binary(id)
            .map(|_| Some(id))
            .ok_or_else(|| format!("{} is open, not as a tile", path.display()));
    }
    if std::fs::symlink_metadata(path).is_err() {
        return Ok(None);
    }
    documents.open_binary(path, &FOLIAGE_TILE).map(Some).map_err(|error| error.to_string())
}

/// The tile with sidecar ID `id`, opened if it isn't open.
fn open_tile(documents: &mut DocumentSet, id: AssetId) -> Result<AssetId, String> {
    if documents.binary(id).is_some() {
        return Ok(id);
    }
    let path = documents.find(id).ok_or_else(|| format!("the tile {id} isn't under the editor's roots"))?;
    let opened = documents.open_binary(&path, &FOLIAGE_TILE).map_err(|error| error.to_string())?;
    if opened != id {
        return Err(format!("{} is {opened}, not the tile {id}", path.display()));
    }
    Ok(id)
}
