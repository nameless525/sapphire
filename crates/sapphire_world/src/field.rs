//! A zone's plants on their way to the renderer's foliage field (M6 G2b, spec §5.12 "Foliage"): what a
//! [`CellHost`](crate::streaming::CellHost) keeps of each scatter set the streamer places, the grass the ring
//! places about the eye ([`ring`], M6 W15a), and what goes to the field a frame.
//!
//! A set placed ([`FieldCells::place`]) is copied out of its archive, its chunks by kind, and goes to the field
//! whole at the next flush: a cell's trees and cover (a cooked set holds no grass since W15a). The grass comes a
//! chunk at a time ([`FieldCells::place_grass`]), as the [ring](ring::GrassRing) places it, at most
//! [`StreamBudget::grass_chunks`](crate::streaming::StreamBudget) chunks a frame (8 on the desktops, 4 on the
//! phones), and goes to the field with the cell its square lies in, so the field holds a cell's plants, set
//! and grass, as one. A grass chunk's plants of a kind are sent as up to four chunks, a quarter of its square each
//! (M6 G11), so the field leaves out what lies beside the view or past the ring by blocks of 8 metres and not of 16.
//! A cell taken out ([`FieldCells::remove`]) or a grass chunk let go of
//! ([`FieldCells::remove_grass`]) leaves the field at the next flush, so nothing it held is lost or left behind.
//! Which kinds are grass is the zone's foliage's to say: a kind a grass rule places (`CookedFoliageKind::grass`).
//!
//! # The zone-resident kinds
//!
//! The kinds a zone keeps resident for as long as it's on stage, whatever streams: its trees
//! ([`FoliageModel::Tree`](sapphire_zone::foliage::FoliageModel)), counted ([`FieldCellStats::resident_kinds`]);
//! the host keeps their meshes loaded with the zone's foliage.
//!
//! # Far trees (M6 W16c)
//!
//! A zone's far trees ([`FieldCells::place_far`]: its trees of kinds with an impostor atlas, every cell's, as the
//! cook gathered them from the sets, `ScatterSet::far_trees`) are held for as long as the zone is, each cell's apart,
//! a chunk a kind ([`CellChunk::far`]), its plants in the order its own set lays them. A cell goes to the field
//! with its set's plants where it holds its set, and with its far trees in their place where it doesn't, so a set
//! placed or let go of swaps the two at one flush, with nothing between: what streams in by distance is handed over
//! by what's held ([`FieldCells::holds_set`]), never by a distance of its own. The field draws a far chunk as its
//! kind's impostors, and casts none.
//!
//! Presentation only: nothing here reaches the simulation.

pub mod ring;

use std::collections::BTreeMap;
use std::ops::Range;

use sapphire_zone::foliage::{ArchivedCookedFoliageKind, FoliageModel, ScatterInstance};
use sapphire_zone::{ArchivedFoliage, ArchivedScatterSet};

/// One chunk of a placed cell: a kind's plants in one chunk square, grass in one quarter of it, and the box round
/// their roots.
#[derive(Clone, Debug, PartialEq)]
pub struct CellChunk {
    /// Its kind's index in the zone's foliage.
    pub kind: u32,
    pub roots_min: [f32; 3],
    pub roots_max: [f32; 3],
    /// Its plants in [`FieldChange::Place`]'s `plants`.
    pub plants: Range<usize>,
    /// It's its cell's far trees of its kind (the [module docs](self#far-trees-m6-w16c)): the field draws it as
    /// impostors, and casts none.
    pub far: bool,
}

/// What [`FieldCells::flush`] hands on: a cell's chunks to place in the field, replacing what it held, or a
/// cell to take out.
#[derive(Debug, PartialEq)]
pub enum FieldChange<'a> {
    Place { coord: [i32; 2], chunks: &'a [CellChunk], plants: &'a [ScatterInstance] },
    Remove { coord: [i32; 2] },
}

/// What [`FieldCells`] holds and did at its last flush, and what the grass ring did (rule R9), beside the field's
/// own counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FieldCellStats {
    /// Cells, chunks and plants held, the ring's grass among them.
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
    /// The ring's grass chunks inside its radius not yet sent: started, or waiting for a later frame's budget.
    pub grass_queued: u32,
    /// The ring's grass chunks held with grass in them, and their clumps (M6 W15a).
    pub grass_chunks: u32,
    pub grass_plants: u32,
    /// The ring's chunks started on the jobs pool at the last frame, and let go of.
    pub grass_started: u32,
    pub grass_dropped: u32,
    /// The time the chunks taken at the last frame took to place on the jobs pool, summed over them, in
    /// microseconds: none of it the frame thread's. A stopwatch's, so never a count row.
    pub grass_place_micros: u32,
    /// The frame thread's wait at the last frame for chunks still on the pool, in microseconds: only where
    /// what's drawn is owed to be the same whatever the pool's timing (a capture, a settle, a bench). A
    /// stopwatch's, so never a count row.
    pub grass_wait_micros: u32,
    /// The ring's batches (a frame's chunks started together) with chunks still on the pool at the last frame,
    /// left for a later one rather than waited for: a frame's grass a frame or more late. Batches, not chunks.
    pub grass_late: u32,
    /// The zone-resident kinds (the [module docs](self#the-zone-resident-kinds)).
    pub resident_kinds: u32,
    /// The zone's far trees held (M6 W16c), and of their cells those whose set isn't held, which send them.
    pub far_trees: u32,
    pub far_cells: u32,
}

/// A kind's plants of one chunk, in a list of its own.
#[derive(Debug, Default)]
struct Part {
    /// A new grass placement still due its first flush.
    pending_grass: bool,
    chunks: Vec<CellChunk>,
    plants: Vec<ScatterInstance>,
}

/// A cell held: its set's plants, if it's placed, its far trees, if the zone has any there (M6 W16c), and the
/// ring's grass chunks in its square, by chunk.
#[derive(Debug, Default)]
struct HeldCell {
    /// The renderer currently holds a version of this cell.
    delivered: bool,
    set: Option<Part>,
    far: Option<Part>,
    grass: BTreeMap<[i32; 2], Part>,
}

impl HeldCell {
    /// What of it goes to the field: its set, else its far trees, then its grass.
    fn sent(&self) -> impl Iterator<Item = &Part> {
        self.set.iter().chain(self.far.iter().filter(|_| self.set.is_none())).chain(self.grass.values())
    }

    /// Whether it holds nothing.
    fn is_empty(&self) -> bool {
        self.set.is_none() && self.far.is_none() && self.grass.is_empty()
    }
}

/// A zone's placed cells and grass, on their way to the field: see the [module docs](self).
#[derive(Debug, Default)]
pub struct FieldCells {
    resident_kinds: u32,
    cells: BTreeMap<[i32; 2], HeldCell>,
    /// Cells to send at the next flush, in the order they changed.
    pending: Vec<[i32; 2]>,
    /// Cells to take out of the field at the next flush.
    removed: Vec<[i32; 2]>,
    /// Plant order for the next grass chunk, reused across placements.
    grass_order: Vec<usize>,
    /// A cell's chunks and plants as sent, kept to allocate nothing once they've grown.
    sending: Part,
    /// Counts each change to the kinds or the cells' sets held (not their grass), so a reader of [`Self::chunks`]
    /// knows when to read again.
    generation: u64,
    stats: FieldCellStats,
}

impl FieldCells {
    /// Takes the kinds of the zone's foliage (`None` for a zone without), as the field was just given them,
    /// which took out every cell it held: which stay resident. Every cell held is sent again at the next flush.
    pub fn set_kinds(&mut self, foliage: Option<&ArchivedFoliage>) {
        self.generation += 1;
        let kinds = foliage.map(|foliage| foliage.kinds.as_slice()).unwrap_or_default();
        let tree =
            |kind: &&ArchivedCookedFoliageKind| matches!(kind.model.to_native(), FoliageModel::Tree(_));
        self.resident_kinds = kinds.iter().filter(tree).count() as u32;
        self.removed.clear();
        for (coord, cell) in &mut self.cells {
            cell.delivered = false;
            if !self.pending.contains(coord) {
                self.pending.push(*coord);
            }
        }
    }

    /// Holds cell `coord`'s plants from `set`, in the zone's space moved by `offset` into the world's, replacing
    /// what it held of a set: they go to the field at the next flush, with its grass.
    pub fn place(&mut self, coord: [i32; 2], set: &ArchivedScatterSet, offset: [f32; 3]) {
        let moved = |point: [f32; 3]| [point[0] + offset[0], point[1] + offset[1], point[2] + offset[2]];
        let mut part = Part {
            pending_grass: false,
            chunks: Vec::with_capacity(set.chunks.len()),
            plants: Vec::with_capacity(set.len()),
        };
        for run in set.runs.iter() {
            let kind = run.kind.to_native();
            let first = run.first_chunk.to_native() as usize;
            for chunk in &set.chunks[first..first + run.chunk_count.to_native() as usize] {
                let range = chunk.first.to_native() as usize
                    ..(chunk.first.to_native() + chunk.count.to_native()) as usize;
                let start = part.plants.len();
                part.plants.extend(range.map(|index| {
                    let plant = set.instance(index);
                    ScatterInstance { position: moved(plant.position), ..plant }
                }));
                part.chunks.push(CellChunk {
                    kind,
                    roots_min: moved(chunk.roots_min.each_ref().map(|value| value.to_native())),
                    roots_max: moved(chunk.roots_max.each_ref().map(|value| value.to_native())),
                    plants: start..part.plants.len(),
                    far: false,
                });
            }
        }
        self.cells.entry(coord).or_default().set = Some(part);
        self.generation += 1;
        self.changed(coord);
    }

    /// Holds the zone's far trees from `set` (M6 W16c, the [module docs](self#far-trees-m6-w16c)), in the zone's space
    /// moved by `offset` into the world's, on its grid of `cell_size` metres, replacing any it held: each cell's
    /// plants of a kind one chunk, in the set's order. Only cells without a set send changed far trees.
    pub fn place_far(&mut self, set: &ArchivedScatterSet, cell_size: f32, offset: [f32; 3]) {
        let moved = |point: [f32; 3]| [point[0] + offset[0], point[1] + offset[1], point[2] + offset[2]];
        let mut far: BTreeMap<[i32; 2], Part> = BTreeMap::new();
        for plant in set.plants() {
            // The cell it stands in, as the cook's grid says (`Grid::cell_of`), in the zone's own space.
            let at = plant.instance.position;
            let cell = [at[0], at[2]].map(|value| (value / cell_size).floor() as i32);
            let part = far.entry(cell).or_default();
            let position = moved(at);
            let index = part.plants.len();
            part.plants.push(ScatterInstance { position, ..plant.instance });
            match part.chunks.last_mut().filter(|chunk| chunk.kind == plant.kind) {
                Some(chunk) => {
                    chunk.roots_min = std::array::from_fn(|axis| chunk.roots_min[axis].min(position[axis]));
                    chunk.roots_max = std::array::from_fn(|axis| chunk.roots_max[axis].max(position[axis]));
                    chunk.plants.end = index + 1;
                }
                None => part.chunks.push(CellChunk {
                    kind: plant.kind,
                    roots_min: position,
                    roots_max: position,
                    plants: index..index + 1,
                    far: true,
                }),
            }
        }
        self.clear_far();
        for (coord, part) in far {
            let cell = self.cells.entry(coord).or_default();
            cell.far = Some(part);
            if cell.set.is_none() {
                self.changed(coord);
            }
        }
    }

    /// Lets go of the zone's far trees (M6 W16c): each cell's leave the field at the next flush, and a cell that
    /// held nothing else with them.
    pub fn clear_far(&mut self) {
        let held: Vec<[i32; 2]> =
            (self.cells.iter()).filter(|(_, cell)| cell.far.is_some()).map(|(coord, _)| *coord).collect();
        for coord in held {
            let cell = self.cells.get_mut(&coord).expect("held");
            cell.far = None;
            if cell.set.is_none() {
                self.changed(coord);
            }
        }
    }

    /// Lets go of cell `coord`'s set: its plants leave the field at the next flush, its far trees taking their
    /// place, and the cell with them if it holds neither far trees nor grass.
    pub fn remove(&mut self, coord: [i32; 2]) {
        if let Some(cell) = self.cells.get_mut(&coord)
            && cell.set.take().is_some()
        {
            self.generation += 1;
            self.changed(coord);
        }
    }

    /// Holds grass chunk `chunk`'s `plants`, each a kind's index and its clump, already in the world's space,
    /// with cell `coord`, whose square its square lies in: they go to the field with the cell at the next flush.
    /// Each kind's are parted by the chunk's quarters, each with a box of its own (see the [module docs](self)).
    /// A chunk with none is held as nothing, and sends its cell again only if it held grass there.
    pub fn place_grass(&mut self, coord: [i32; 2], chunk: [i32; 2], plants: &[(u32, ScatterInstance)]) {
        if plants.is_empty() {
            // A chunk with no grass sends nothing: its cell is sent again only if it held some there.
            self.remove_grass(coord, chunk);
            return;
        }
        let mut part = Part { pending_grass: true, ..Part::default() };
        // The quarters part at the middle of the plants' own box, so they hold wherever the zone lies.
        let range = |axis: usize| {
            plants
                .iter()
                .map(|(_, plant)| plant.position[axis])
                .fold((f32::MAX, f32::MIN), |(low, high), at| (low.min(at), high.max(at)))
        };
        let middle = [0, 2].map(|axis| {
            let (low, high) = range(axis);
            (low + high) * 0.5
        });
        let quarter = |plant: &ScatterInstance| {
            u32::from(plant.position[0] > middle[0]) + 2 * u32::from(plant.position[2] > middle[1])
        };
        self.grass_order.clear();
        self.grass_order.extend(0..plants.len());
        self.grass_order.sort_unstable_by_key(|&index| {
            let (kind, plant) = &plants[index];
            (*kind, quarter(plant), index)
        });
        let mut block = None;
        for &index in &self.grass_order {
            let (kind, plant) = &plants[index];
            let same = block.replace((*kind, quarter(plant))) == Some((*kind, quarter(plant)));
            let start = part.plants.len();
            part.plants.push(*plant);
            match part.chunks.last_mut().filter(|_| same) {
                Some(last) => {
                    last.roots_min =
                        std::array::from_fn(|axis| last.roots_min[axis].min(plant.position[axis]));
                    last.roots_max =
                        std::array::from_fn(|axis| last.roots_max[axis].max(plant.position[axis]));
                    last.plants.end = start + 1;
                }
                None => part.chunks.push(CellChunk {
                    kind: *kind,
                    roots_min: plant.position,
                    roots_max: plant.position,
                    plants: start..start + 1,
                    far: false,
                }),
            }
        }
        self.cells.entry(coord).or_default().grass.insert(chunk, part);
        self.changed(coord);
    }

    /// Lets go of grass chunk `chunk` of cell `coord`: it leaves the field at the next flush.
    pub fn remove_grass(&mut self, coord: [i32; 2], chunk: [i32; 2]) {
        if let Some(cell) = self.cells.get_mut(&coord)
            && cell.grass.remove(&chunk).is_some()
        {
            self.changed(coord);
        }
    }

    /// Lets go of every grass chunk, the cells' sets and far trees staying.
    pub fn clear_grass(&mut self) {
        let held: Vec<[i32; 2]> =
            (self.cells.iter()).filter(|(_, cell)| !cell.grass.is_empty()).map(|(coord, _)| *coord).collect();
        for coord in held {
            self.cells.get_mut(&coord).expect("held").grass.clear();
            self.changed(coord);
        }
    }

    /// Lets go of every cell and every grass chunk, as a zone leaving does: each leaves the field at the next
    /// flush.
    pub fn clear(&mut self) {
        self.generation += 1;
        for (coord, cell) in std::mem::take(&mut self.cells) {
            if cell.delivered && !self.removed.contains(&coord) {
                self.removed.push(coord);
            }
        }
        self.pending.clear();
    }

    /// Marks cell `coord` to be sent at the next flush.
    fn changed(&mut self, coord: [i32; 2]) {
        if let Some(index) = self.removed.iter().position(|&removed| removed == coord) {
            self.removed.remove(index);
            self.cells.get_mut(&coord).expect("a replacement cell").delivered = true;
        }
        if !self.pending.contains(&coord) {
            self.pending.push(coord);
        }
    }

    /// A frame's changes to the field, into `send`: the cells taken out, then each cell changed, in the order
    /// it changed, whole, its set's chunks and then its grass by chunk ([`FieldChange::Place`] replaces what the
    /// field held of it). A cell left with neither a set nor grass is taken out.
    pub fn flush(&mut self, mut send: impl FnMut(FieldChange<'_>)) {
        let mut placed = 0;
        let mut removed = self.removed.len() as u32;
        let mut grass_sent = 0;
        for coord in self.removed.drain(..) {
            send(FieldChange::Remove { coord });
        }
        for coord in self.pending.drain(..) {
            let Some(cell) = self.cells.get_mut(&coord) else { continue };
            if cell.is_empty() {
                if cell.delivered {
                    removed += 1;
                    send(FieldChange::Remove { coord });
                }
                self.cells.remove(&coord);
                continue;
            }
            cell.delivered = true;
            for part in cell.grass.values_mut() {
                grass_sent += u32::from(std::mem::take(&mut part.pending_grass));
            }
            let sending = &mut self.sending;
            sending.chunks.clear();
            sending.plants.clear();
            for part in cell.sent() {
                let base = sending.plants.len();
                sending.plants.extend_from_slice(&part.plants);
                sending.chunks.extend(part.chunks.iter().map(|chunk| CellChunk {
                    plants: chunk.plants.start + base..chunk.plants.end + base,
                    ..chunk.clone()
                }));
            }
            placed += 1;
            send(FieldChange::Place { coord, chunks: &sending.chunks, plants: &sending.plants });
        }
        let parts = || self.cells.values().flat_map(HeldCell::sent);
        let far =
            || self.cells.values().filter_map(|cell| cell.far.as_ref().map(|far| (far, cell.set.is_none())));
        let plants: usize = parts().map(|part| part.plants.len()).sum();
        let grass = || self.cells.values().flat_map(|cell| cell.grass.values());
        self.stats = FieldCellStats {
            cells: self.cells.len() as u32,
            chunks: parts().map(|part| part.chunks.len() as u32).sum(),
            plants: plants as u32,
            bytes: (plants * size_of::<ScatterInstance>()) as u64,
            placed,
            removed,
            grass_sent,
            grass_chunks: grass().count() as u32,
            grass_plants: grass().map(|part| part.plants.len() as u32).sum(),
            resident_kinds: self.resident_kinds,
            far_trees: far().map(|(far, _)| far.plants.len() as u32).sum(),
            far_cells: far().filter(|(_, sent)| *sent).count() as u32,
            ..FieldCellStats::default()
        };
    }

    /// Whether cell `coord`'s set is held: what grass placed by it keeps its distance from is in.
    #[must_use]
    pub fn holds_set(&self, coord: [i32; 2]) -> bool {
        self.cells.get(&coord).is_some_and(|cell| cell.set.is_some())
    }

    /// Cell `coord`'s set's plants, each with its kind, in the world's space: none for a cell without one.
    pub fn set_plants(&self, coord: [i32; 2]) -> impl Iterator<Item = (u32, ScatterInstance)> + '_ {
        let set = self.cells.get(&coord).and_then(|cell| cell.set.as_ref());
        set.into_iter().flat_map(|set| {
            (set.chunks.iter())
                .flat_map(|chunk| set.plants[chunk.plants.clone()].iter().map(|plant| (chunk.kind, *plant)))
        })
    }

    /// Whether nothing waits to go to the field: no cell to send or take out.
    #[must_use]
    pub fn settled(&self) -> bool {
        self.pending.is_empty() && self.removed.is_empty()
    }

    /// What it held and did at the last flush; the ring's counts are its host's to add.
    #[must_use]
    pub fn stats(&self) -> FieldCellStats {
        self.stats
    }

    /// Every chunk of the cells' sets held, sent or not, each with its set's plants it ranges over: the trees and the
    /// cover the zone has in, never the ring's grass, which falling leaves are shed from (M6 G5, `crate::shed`).
    pub fn chunks(&self) -> impl Iterator<Item = (&CellChunk, &[ScatterInstance])> {
        let sets = self.cells.values().filter_map(|cell| cell.set.as_ref());
        sets.flat_map(|set| set.chunks.iter().map(|chunk| (chunk, &set.plants[..])))
    }

    /// A count that changes whenever the kinds or the cells' sets held do (never the grass), and only then: what a
    /// reader of [`Self::chunks`] compares to know when to read them again.
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.generation
    }
}

#[cfg(test)]
mod tests;
