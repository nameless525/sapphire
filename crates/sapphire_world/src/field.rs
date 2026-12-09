//! A zone's plants on their way to the renderer's foliage field (M6 G2b, spec §5.12 "Foliage"): what a
//! [`CellHost`](crate::streaming::CellHost) keeps of each scatter set the streamer places, and hands on a frame at
//! a time.
//!
//! A set placed ([`FieldCells::place`]) is copied out of its archive, its chunks by kind with the zone's grass
//! last: a cell's trees and cover go to the field the frame after it activates, whole, and its grass at most
//! [`StreamBudget::grass_chunks`](crate::streaming::StreamBudget) chunks a frame over every cell (8 on the
//! desktops, 4 on the phones), the rest queued, nearest-placed cell first ([`FieldCells::flush`]). A cell taken
//! out ([`FieldCells::remove`]) leaves the field at the next flush, queued grass and all, so nothing it held is
//! lost or left behind. Which kinds are grass is the zone's foliage's to say ([`FieldCells::set_kinds`]): a kind
//! a grass rule places (`CookedFoliageKind::grass`). The grass is G1a's cooked grass until W15a's rings.
//!
//! # The zone-resident kinds
//!
//! The kinds a zone keeps resident for as long as it's on stage, whatever streams: its trees
//! ([`FoliageModel::Tree`](sapphire_zone::foliage::FoliageModel)), which W16's far layer draws past the
//! activation radius as impostors. Until W16 bakes them nothing draws them there; the set is held and counted
//! ([`FieldCellStats::resident_kinds`]), and the host keeps their meshes loaded with the zone's foliage.
//!
//! Presentation only: nothing here reaches the simulation.

use std::collections::BTreeMap;
use std::ops::Range;

use sapphire_zone::foliage::{ArchivedCookedFoliageKind, FoliageModel, ScatterInstance};
use sapphire_zone::{ArchivedFoliage, ArchivedScatterSet};

/// One chunk of a placed cell: a kind's plants in one chunk square, and the box round their roots.
#[derive(Clone, Debug, PartialEq)]
pub struct CellChunk {
    /// Its kind's index in the zone's foliage.
    pub kind: u32,
    pub roots_min: [f32; 3],
    pub roots_max: [f32; 3],
    /// Its plants in [`FieldChange::Place`]'s `plants`.
    pub plants: Range<usize>,
}

/// What [`FieldCells::flush`] hands on: a cell's chunks to place in the field, replacing what it held, or a
/// cell to take out.
#[derive(Debug, PartialEq)]
pub enum FieldChange<'a> {
    Place { coord: [i32; 2], chunks: &'a [CellChunk], plants: &'a [ScatterInstance] },
    Remove { coord: [i32; 2] },
}

/// What [`FieldCells`] holds and did at its last flush (rule R9), beside the field's own counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FieldCellStats {
    /// Cells, chunks and plants held.
    pub cells: u32,
    pub chunks: u32,
    pub plants: u32,
    /// Bytes of plants held here, 16 a plant.
    pub bytes: u64,
    /// The last flush's cells placed (whole or in part) and taken out, and grass chunks it sent: that flush's
    /// alone, so a reader sampling one frame in several misses the flushes between.
    pub placed: u32,
    pub removed: u32,
    pub grass_sent: u32,
    /// Grass chunks waiting for a later frame's budget.
    pub grass_queued: u32,
    /// The zone-resident kinds (the [module docs](self#the-zone-resident-kinds)).
    pub resident_kinds: u32,
}

/// A placed cell: its chunks, grass last, and how many have gone to the field.
#[derive(Debug)]
struct HeldCell {
    chunks: Vec<CellChunk>,
    plants: Vec<ScatterInstance>,
    /// Its chunks that aren't grass, which go at once.
    first_grass: usize,
    /// Chunks sent to the field: `None` before its first flush.
    sent: Option<usize>,
}

/// A zone's placed cells, on their way to the field: see the [module docs](self).
#[derive(Debug, Default)]
pub struct FieldCells {
    /// Whether each of the zone's kinds is grass.
    grass: Vec<bool>,
    resident_kinds: u32,
    cells: BTreeMap<[i32; 2], HeldCell>,
    /// Cells with chunks still to send, in the order they were placed.
    pending: Vec<[i32; 2]>,
    /// Cells to take out of the field at the next flush.
    removed: Vec<[i32; 2]>,
    stats: FieldCellStats,
}

impl FieldCells {
    /// Takes the kinds of the zone's foliage (`None` for a zone without), as the field was just given them,
    /// which took out every cell it held: which are grass, and which stay resident. Every cell held is sent
    /// again from the next flush, its grass within the budget.
    pub fn set_kinds(&mut self, foliage: Option<&ArchivedFoliage>) {
        let kinds = foliage.map(|foliage| foliage.kinds.as_slice()).unwrap_or_default();
        self.grass = kinds.iter().map(|kind| kind.grass).collect();
        let tree =
            |kind: &&ArchivedCookedFoliageKind| matches!(kind.model.to_native(), FoliageModel::Tree(_));
        self.resident_kinds = kinds.iter().filter(tree).count() as u32;
        self.removed.clear();
        let grass = &self.grass;
        for (coord, cell) in &mut self.cells {
            cell.chunks.sort_by_key(|chunk| grass.get(chunk.kind as usize).copied().unwrap_or(false));
            cell.first_grass = cell
                .chunks
                .iter()
                .filter(|chunk| !grass.get(chunk.kind as usize).copied().unwrap_or(false))
                .count();
            cell.sent = None;
            if !self.pending.contains(coord) {
                self.pending.push(*coord);
            }
        }
    }

    /// Holds cell `coord`'s plants from `set`, in the zone's space moved by `offset` into the world's, replacing
    /// what it held: its chunks that aren't grass go to the field at the next flush, and its grass within the
    /// budget.
    pub fn place(&mut self, coord: [i32; 2], set: &ArchivedScatterSet, offset: [f32; 3]) {
        let moved = |point: [f32; 3]| [point[0] + offset[0], point[1] + offset[1], point[2] + offset[2]];
        let mut chunks = Vec::with_capacity(set.chunks.len());
        let mut plants = Vec::with_capacity(set.len());
        let mut grass = Vec::new();
        for run in set.runs.iter() {
            let kind = run.kind.to_native();
            let first = run.first_chunk.to_native() as usize;
            for chunk in &set.chunks[first..first + run.chunk_count.to_native() as usize] {
                let range = chunk.first.to_native() as usize
                    ..(chunk.first.to_native() + chunk.count.to_native()) as usize;
                let start = plants.len();
                plants.extend(range.map(|index| {
                    let plant = set.instance(index);
                    ScatterInstance { position: moved(plant.position), ..plant }
                }));
                let held = CellChunk {
                    kind,
                    roots_min: moved(chunk.roots_min.each_ref().map(|value| value.to_native())),
                    roots_max: moved(chunk.roots_max.each_ref().map(|value| value.to_native())),
                    plants: start..plants.len(),
                };
                if self.grass.get(kind as usize).copied().unwrap_or(false) {
                    grass.push(held);
                } else {
                    chunks.push(held);
                }
            }
        }
        let first_grass = chunks.len();
        chunks.append(&mut grass);
        self.removed.retain(|&removed| removed != coord);
        self.cells.insert(coord, HeldCell { chunks, plants, first_grass, sent: None });
        if !self.pending.contains(&coord) {
            self.pending.push(coord);
        }
    }

    /// Lets go of cell `coord`, queued grass and all: it leaves the field at the next flush.
    pub fn remove(&mut self, coord: [i32; 2]) {
        if self.cells.remove(&coord).is_some() {
            self.pending.retain(|&pending| pending != coord);
            if !self.removed.contains(&coord) {
                self.removed.push(coord);
            }
        }
    }

    /// Lets go of every cell, as a zone leaving does: each leaves the field at the next flush.
    pub fn clear(&mut self) {
        for coord in std::mem::take(&mut self.cells).into_keys() {
            if !self.removed.contains(&coord) {
                self.removed.push(coord);
            }
        }
        self.pending.clear();
    }

    /// A frame's changes to the field, into `send`: the cells taken out, then each cell waiting, in the order
    /// placed, with its chunks that aren't grass and as many more grass chunks as `grass_chunks` a frame leaves,
    /// shared over every cell. A cell is sent whole each time ([`FieldChange::Place`] replaces what the field
    /// held of it).
    pub fn flush(&mut self, grass_chunks: u32, mut send: impl FnMut(FieldChange<'_>)) {
        let (mut placed, mut grass_sent) = (0, 0);
        let removed = self.removed.len() as u32;
        for coord in self.removed.drain(..) {
            send(FieldChange::Remove { coord });
        }
        let mut budget = grass_chunks as usize;
        let cells = &mut self.cells;
        self.pending.retain(|coord| {
            let cell = cells.get_mut(coord).expect("a pending cell is held");
            let from = cell.sent.unwrap_or(cell.first_grass).max(cell.first_grass);
            let to = (from + budget).min(cell.chunks.len());
            if cell.sent.is_none() || to > from {
                budget -= to - from;
                grass_sent += (to - from) as u32;
                placed += 1;
                cell.sent = Some(to);
                send(FieldChange::Place { coord: *coord, chunks: &cell.chunks[..to], plants: &cell.plants });
            }
            cell.sent != Some(cell.chunks.len())
        });
        let plants: usize = self.cells.values().map(|cell| cell.plants.len()).sum();
        self.stats = FieldCellStats {
            cells: self.cells.len() as u32,
            chunks: self.cells.values().map(|cell| cell.chunks.len() as u32).sum(),
            plants: plants as u32,
            bytes: (plants * size_of::<ScatterInstance>()) as u64,
            placed,
            removed,
            grass_sent,
            grass_queued: (self.pending.iter())
                .map(|coord| {
                    let cell = &self.cells[coord];
                    (cell.chunks.len() - cell.sent.unwrap_or(cell.first_grass).max(cell.first_grass)) as u32
                })
                .sum(),
            resident_kinds: self.resident_kinds,
        };
    }

    /// Whether nothing waits to go to the field: no cell to take out, and every chunk of every cell sent.
    #[must_use]
    pub fn settled(&self) -> bool {
        self.pending.is_empty() && self.removed.is_empty()
    }

    /// What it held and did at the last flush.
    #[must_use]
    pub fn stats(&self) -> FieldCellStats {
        self.stats
    }
}

#[cfg(test)]
mod tests;
