//! The zone on stage's grass, placed about the camera on the jobs pool (M6 W15a, spec §5.12 "Foliage"): the
//! ring's chunks ([`GrassRing`]) placed by `sapphire_zone::foliage::ring` and handed to the zone's
//! [`FieldCells`] with the cells they lie in.
//!
//! - **The bed** ([`GrassBed`]) is what a chunk is placed from, made once a zone when its foliage's kinds are in
//!   the field and every terrain tile is in: the foliage document the `.sfoliage` carries, the zone's terrain
//!   field (its simulation's, kept by the server's bytes, [`CpuResident`]), its tiles' cover and what of the zone
//!   its grass keeps off (its splines and water: footprints are a cook's alone, so a foliage document refuses a
//!   grass rule that names them). It's made on a job ([`BedParts`] gathered first), since reading the document
//!   and the zone's water is a millisecond's work. A zone without grass, or without terrain, makes none and
//!   places nothing. It keeps the tiles' bytes it was made from: no hook re-places grass on a live tile edit.
//! - **A frame** follows the eye: the ring lets go of the chunks past it and starts its budget of those it lacks,
//!   nearest first, each a task of the async compute pool ([`sapphire_jobs::spawn_async`]), none on the frame's
//!   thread. A later frame's content update takes the ones done and leaves the rest running for the next
//!   (the pool is shared with decodes and shader builds, and its contract is work nothing waits on), counting
//!   them late. Where what's drawn is owed to be the same whatever the pool's timing (a capture, a settle, a
//!   counted or timed walk: [`crate::Content::set_grass_waits`]) it waits for them instead, so a chunk started
//!   on frame N goes to the field on frame N + 1, never later, and the wait is timed.
//! - **What a chunk is placed among**: a grass rule that keeps off kinds the rules placed (an oak's trunk) reads
//!   their plants from the cells held, so a chunk waits until every cell its reach meets that has a set is held.
//!   It gathers them on the frame's thread as it starts the chunk (the bench's grass keeps off none). A chunk
//!   whose cells never all come held (a keep-off's cell left unheld under a focus held far off) waits for good,
//!   and a capture's settle with it: the bench's grass keeps off nothing, so its reach is 0 and it can't.
//!
//! Presentation only: nothing here reaches the simulation.

use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Condvar, Mutex, PoisonError, mpsc};

use sapphire_assets::{AssetServer, CpuResident, Handle};
use sapphire_time::Stopwatch;
use sapphire_world::field::ring::{GrassRing, RingStats};
use sapphire_world::field::{FieldCellStats, FieldCells};
use sapphire_zone::foliage::{
    CHUNK_SIZE, FoliageDocument, Placed, Region, ScatterInstance, Surroundings, TileCover, chunk_region,
    grass_reach, place_grass_chunk,
};
use sapphire_zone::terrain::{ArchivedTerrainTile, TerrainTile};
use sapphire_zone::{Foliage, Zone};

use crate::LOG_TARGET;

/// A terrain tile the bed keeps, by the server's bytes.
struct Tile(CpuResident<TerrainTile>);

impl AsRef<ArchivedTerrainTile> for Tile {
    fn as_ref(&self) -> &ArchivedTerrainTile {
        self.0.view()
    }
}

/// What a zone's grass chunks are placed from: see the [module docs](self).
pub(crate) struct GrassBed {
    zone: CpuResident<Zone>,
    cover: TileCover<Tile>,
    foliage: FoliageDocument,
    around: Surroundings,
    /// How far past a chunk the plants its grass keeps off must be held: [`grass_reach`].
    reach: f32,
    /// The zone's grid, and the cells it has a set for, ascending.
    cell_size: f32,
    planned: Vec<[i32; 2]>,
}

/// What a zone's [`GrassBed`] is made of, gathered on the frame's thread: the server's bytes, shared, and the
/// grass's text, copied. Making the bed of it (reading the text, keeping off the zone's water) is a job's.
struct BedParts {
    zone: CpuResident<Zone>,
    grass: String,
    tiles: Vec<Tile>,
}

impl BedParts {
    /// The parts of `zone`'s bed, whose foliage is `foliage` and whose terrain's tiles are `tiles`: `None` for
    /// a zone with no grass, or while something it needs is still loading (`Err(())`).
    fn of(
        server: &AssetServer,
        zone: &Handle<Zone>,
        foliage: &Handle<Foliage>,
        tiles: &[Handle<TerrainTile>],
    ) -> Result<Option<Self>, ()> {
        let (Some(zone), Some(read)) = (server.cpu_resident(zone), server.get(foliage)) else {
            return Err(());
        };
        if read.grass.is_empty() {
            return Ok(None);
        }
        let grass = read.grass.as_str().to_owned();
        let tiles: Option<Vec<Tile>> = tiles.iter().map(|tile| server.cpu_resident(tile).map(Tile)).collect();
        Ok(Some(Self { zone, grass, tiles: tiles.ok_or(())? }))
    }
}

impl GrassBed {
    /// The bed `parts` make, on a job: `None` for a zone whose grass doesn't read or that has no terrain.
    fn of(parts: BedParts) -> Option<Self> {
        let BedParts { zone, grass, tiles } = parts;
        let foliage = match FoliageDocument::of_grass(&grass) {
            Ok(Some(foliage)) => foliage,
            Ok(None) => return None,
            Err(error) => {
                tracing::warn!(target: LOG_TARGET, %error, "a zone's grass doesn't read: it grows none");
                return None;
            }
        };
        let view = zone.view();
        if view.simulation.terrain.as_ref().is_none() {
            tracing::info!(target: LOG_TARGET, "a zone's grass grows on terrain alone, and it has none");
            return None;
        }
        let around = match Surroundings::of_cooked(view) {
            Ok(around) => around,
            Err(error) => {
                tracing::warn!(target: LOG_TARGET, %error, "a zone's grass can't keep off its water: it grows none");
                return None;
            }
        };
        let cell_size = view.presentation.cell_size.to_native();
        let mut planned: Vec<[i32; 2]> = (view.presentation.foliage.as_ref())
            .map(|foliage| {
                foliage
                    .cells
                    .iter()
                    .map(|cell| cell.coord.each_ref().map(|value| value.to_native()))
                    .collect()
            })
            .unwrap_or_default();
        planned.sort_unstable();
        let reach = grass_reach(&foliage);
        let cover = TileCover::new(cell_size, tiles);
        Some(Self { zone, cover, foliage, around, reach, cell_size, planned })
    }

    /// Chunk `chunk`'s clumps, among `near`, into `out`.
    fn place(&self, chunk: [i32; 2], near: &[Placed], out: &mut Vec<Placed>) {
        match self.zone.view().simulation.terrain.as_ref() {
            Some(field) => {
                place_grass_chunk(&self.foliage, field, &self.cover, &self.around, chunk, near, out)
            }
            None => out.clear(),
        }
    }

    /// The cell of the zone's grid chunk `chunk`'s square lies in (its middle's).
    fn cell_of(&self, chunk: [i32; 2]) -> [i32; 2] {
        chunk.map(|at| ((at as f32 + 0.5) * CHUNK_SIZE / self.cell_size).floor() as i32)
    }

    /// The cells of the zone's grid `region` meets.
    fn cells_meeting(&self, region: Region) -> impl Iterator<Item = [i32; 2]> + use<> {
        let cell = |at: f32| (at / self.cell_size).floor() as i32;
        let (x, z) = (cell(region.min[0])..=cell(region.max[0]), cell(region.min[1])..=cell(region.max[1]));
        z.flat_map(move |z| x.clone().map(move |x| [x, z]))
    }
}

/// A chunk placed on the pool: its clumps and the microseconds it took.
type Done = (Vec<Placed>, u32);

/// Where a chunk of a [`Batch`] is.
#[derive(Clone, Debug, Default)]
enum Slot {
    #[default]
    Running,
    Done(Done),
    Taken,
}

/// A frame's chunks on the pool: where each one is.
struct Batch {
    chunks: Vec<[i32; 2]>,
    slots: Mutex<Vec<Slot>>,
    finished: Condvar,
}

impl Batch {
    fn new(chunks: Vec<[i32; 2]>) -> Self {
        let slots = Mutex::new(vec![Slot::Running; chunks.len()]);
        Self { chunks, slots, finished: Condvar::new() }
    }

    /// Hands chunk `slot` its `done`, from the pool.
    fn finish(&self, slot: usize, done: Done) {
        let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        slots[slot] = Slot::Done(done);
        self.finished.notify_all();
    }
}

/// The batches started and not yet all taken, oldest first (M6 W15a): a frame's follow adds one, and a frame's
/// take hands over each chunk done, waiting first for the rest if told to. However the follows and takes come,
/// no chunk started is lost (a second follow before a take adds a batch beside the first).
#[derive(Default)]
struct InFlight {
    batches: Vec<Arc<Batch>>,
}

impl InFlight {
    fn push(&mut self, batch: Arc<Batch>) {
        self.batches.push(batch);
    }

    fn is_empty(&self) -> bool {
        self.batches.is_empty()
    }

    /// Hands `take` each chunk done, oldest first, with its clumps and pool time: with `wait`, after waiting for
    /// every chunk still running. Returns how many batches were left running.
    fn take(&mut self, wait: bool, mut take: impl FnMut([i32; 2], Done)) -> u32 {
        let mut running = 0;
        self.batches.retain(|batch| {
            let mut slots = batch.slots.lock().unwrap_or_else(PoisonError::into_inner);
            if wait {
                while slots.iter().any(|slot| matches!(slot, Slot::Running)) {
                    slots = batch.finished.wait(slots).unwrap_or_else(PoisonError::into_inner);
                }
            }
            let mut left = false;
            for (chunk, slot) in batch.chunks.iter().zip(slots.iter_mut()) {
                match std::mem::replace(slot, Slot::Taken) {
                    Slot::Done(placed) => take(*chunk, placed),
                    Slot::Running => (*slot, left) = (Slot::Running, true),
                    Slot::Taken => {}
                }
            }
            running += u32::from(left);
            left
        });
        running
    }
}

/// The zone on stage's grass: see the [module docs](self).
#[derive(Default)]
pub(crate) struct ZoneGrass {
    ring: GrassRing,
    /// The zone's bed: `None` until it's made, `Some(None)` for a zone that grows no grass.
    bed: Option<Option<Arc<GrassBed>>>,
    /// The bed on its way from a job, until it's made.
    making: Option<mpsc::Receiver<Option<GrassBed>>>,
    batches: InFlight,
    /// Wait at a take for every chunk still on the pool: [`crate::Content::set_grass_waits`].
    waits: bool,
    /// The eye has been followed since the zone came: the ring knows what it wants.
    followed: bool,
    /// The zone's space moved into the world's.
    offset: [f32; 3],
    start: Vec<[i32; 2]>,
    dropped: Vec<[i32; 2]>,
    clumps: Vec<(u32, ScatterInstance)>,
    /// The time on the pool of the chunks taken at the last update, in microseconds: 0 on a frame that took none.
    micros: u32,
    /// The frame thread's wait at the last update, in microseconds, and the batches it left running.
    wait_micros: u32,
    late: u32,
}

impl ZoneGrass {
    /// Lets go of the zone's grass, as the zone leaves or another comes: a batch still running is forgotten.
    pub(crate) fn clear(&mut self) {
        self.ring.clear();
        self.bed = None;
        self.making = None;
        self.batches = InFlight::default();
        self.followed = false;
        (self.micros, self.wait_micros, self.late) = (0, 0, 0);
    }

    /// Waits at each take for every chunk still on the pool (`true`), as a capture, a settle and a counted or
    /// timed walk must; or (`false`, the default, as a game) takes what's done and leaves the rest for later.
    pub(crate) fn set_waits(&mut self, waits: bool) {
        self.waits = waits;
    }

    /// Takes the chunks started on earlier frames that are done into `cells`: the ones the ring still holds,
    /// each with the cell it lies in. Waits for those still running only if told to ([`Self::set_waits`]), and
    /// otherwise leaves them for a later frame. Called with the content's update, before the cells flush.
    pub(crate) fn take_placed(&mut self, cells: &mut FieldCells) {
        (self.micros, self.wait_micros, self.late) = (0, 0, 0);
        let Some(Some(bed)) = &self.bed else { return };
        if self.batches.is_empty() {
            return;
        }
        let (offset, ring, clumps, micros) =
            (self.offset, &mut self.ring, &mut self.clumps, &mut self.micros);
        let stopwatch = Stopwatch::start();
        let mut waited = None;
        let running = self.batches.take(self.waits, |chunk, (plants, taken)| {
            // The first chunk handed over comes after any wait.
            waited.get_or_insert_with(|| stopwatch.elapsed());
            *micros = micros.saturating_add(taken);
            if !ring.placed(chunk) {
                return;
            }
            clumps.clear();
            clumps.extend(plants.iter().map(|plant| {
                let [x, y, z] = plant.instance.position;
                let position = [x + offset[0], y + offset[1], z + offset[2]];
                (plant.kind, ScatterInstance { position, ..plant.instance })
            }));
            cells.place_grass(bed.cell_of(chunk), chunk, clumps);
        });
        if self.waits {
            let waited = waited.unwrap_or_else(|| stopwatch.elapsed());
            self.wait_micros = u32::try_from(waited.as_micros()).unwrap_or(u32::MAX);
        }
        self.late = running;
    }

    /// Follows the eye at `eye`, in the zone's space (`[x, z]`), the zone's space `offset` from the world's: the
    /// chunks past the ring of `radius` metres let go of in `cells`, and at most `budget` it lacks started on
    /// the pool. Makes the zone's bed first, once its foliage's kinds are in the field (`kinds_set`) and
    /// everything it's made of is in.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn follow(
        &mut self,
        server: &AssetServer,
        (zone, foliage, tiles): (&Handle<Zone>, Option<&Handle<Foliage>>, &[Handle<TerrainTile>]),
        kinds_set: bool,
        cells: &mut FieldCells,
        eye: [f32; 2],
        offset: [f32; 3],
        (radius, budget): (f32, u32),
    ) {
        if !kinds_set {
            return;
        }
        if self.bed.is_none() && !self.make_bed(server, (zone, foliage, tiles)) {
            return;
        }
        let Some(Some(bed)) = &self.bed else { return };
        let bed = Arc::clone(bed);
        self.offset = offset;
        self.followed = true;
        self.start.clear();
        self.dropped.clear();
        let ready = |chunk: [i32; 2]| {
            bed.reach <= 0.0
                || bed
                    .cells_meeting(chunk_region(chunk).grown(bed.reach))
                    .all(|cell| bed.planned.binary_search(&cell).is_err() || cells.holds_set(cell))
        };
        self.ring.follow(eye, radius, budget, ready, &mut self.start, &mut self.dropped);
        for &chunk in &self.dropped {
            cells.remove_grass(bed.cell_of(chunk), chunk);
        }
        if self.start.is_empty() {
            return;
        }
        let batch = Arc::new(Batch::new(self.start.clone()));
        for (slot, &chunk) in self.start.iter().enumerate() {
            let near = if bed.reach > 0.0 { near(&bed, cells, chunk, offset) } else { Vec::new() };
            let (bed, batch) = (Arc::clone(&bed), Arc::clone(&batch));
            sapphire_jobs::spawn_async(move || {
                let stopwatch = Stopwatch::start();
                let mut out = Vec::new();
                // A panic places nothing rather than leave the next frame waiting.
                let placed = std::panic::catch_unwind(AssertUnwindSafe(|| bed.place(chunk, &near, &mut out)));
                if placed.is_err() {
                    out.clear();
                }
                let micros = u32::try_from(stopwatch.elapsed().as_micros()).unwrap_or(u32::MAX);
                batch.finish(slot, (out, micros));
            });
        }
        self.batches.push(batch);
    }

    /// Makes the zone's bed on a job once everything it's made of is in, and takes it once made: whether it's
    /// known now. A stage that waits ([`Self::set_waits`]) waits for the job, so its grass starts on the same
    /// frame whatever the pool's timing.
    fn make_bed(
        &mut self,
        server: &AssetServer,
        (zone, foliage, tiles): (&Handle<Zone>, Option<&Handle<Foliage>>, &[Handle<TerrainTile>]),
    ) -> bool {
        if self.making.is_none() {
            let parts = match foliage.map(|foliage| BedParts::of(server, zone, foliage, tiles)) {
                None | Some(Ok(None)) => {
                    self.bed = Some(None);
                    return true;
                }
                Some(Err(())) => return false,
                Some(Ok(Some(parts))) => parts,
            };
            let (sender, receiver) = mpsc::sync_channel(1);
            sapphire_jobs::spawn_async(move || {
                // A panic drops the sender, and the zone grows no grass.
                let _ = sender.send(GrassBed::of(parts));
            });
            self.making = Some(receiver);
        }
        let Some(making) = &self.making else { return false };
        // `None` from a job that panicked.
        let made = if self.waits {
            making.recv().ok()
        } else {
            match making.try_recv() {
                Ok(bed) => Some(bed),
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(mpsc::TryRecvError::Disconnected) => None,
            }
        };
        self.making = None;
        self.bed = Some(made.flatten().map(Arc::new));
        true
    }

    /// Whether every chunk inside the ring is in the field: the eye followed, nothing started still to come, and
    /// nothing waiting to start. A zone that grows no grass is settled once that's known.
    pub(crate) fn settled(&self) -> bool {
        match &self.bed {
            Some(None) => true,
            Some(Some(_)) => self.followed && self.batches.is_empty() && self.ring.settled(),
            None => false,
        }
    }

    /// The ring's counters, laid over the cells' (rule R9).
    pub(crate) fn stats(&self, mut stats: FieldCellStats) -> FieldCellStats {
        let RingStats { placing, started, dropped, waiting, .. } = self.ring.stats();
        stats.grass_queued = placing + waiting;
        stats.grass_started = started;
        stats.grass_dropped = dropped;
        stats.grass_place_micros = self.micros;
        stats.grass_wait_micros = self.wait_micros;
        stats.grass_late = self.late;
        stats
    }
}

/// The plants of the cells held that chunk `chunk`'s grass keeps its distance from, in the zone's space: every
/// plant of a set within the grass's reach of its square.
fn near(bed: &GrassBed, cells: &FieldCells, chunk: [i32; 2], offset: [f32; 3]) -> Vec<Placed> {
    let region = chunk_region(chunk).grown(bed.reach);
    let mut near = Vec::new();
    for cell in bed.cells_meeting(region) {
        for (kind, plant) in cells.set_plants(cell) {
            let [x, y, z] = plant.position;
            let position = [x - offset[0], y - offset[1], z - offset[2]];
            if region.holds(position[0], position[2]) {
                near.push(Placed { kind, id: 0, instance: ScatterInstance { position, ..plant } });
            }
        }
    }
    near
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A batch of `chunks`, each `[n, 0]`.
    fn batch(chunks: std::ops::Range<i32>) -> Arc<Batch> {
        Arc::new(Batch::new(chunks.map(|at| [at, 0]).collect()))
    }

    /// What a take hands over, each chunk as its `x` × 100 plus its pool time, and the batches it left running.
    fn took(in_flight: &mut InFlight, wait: bool) -> (Vec<i32>, u32) {
        let mut took = Vec::new();
        let running = in_flight.take(wait, |chunk, (_, micros)| took.push(chunk[0] * 100 + micros as i32));
        (took, running)
    }

    #[test]
    fn a_take_hands_over_whats_done_and_leaves_the_rest_for_later() {
        let mut in_flight = InFlight::default();
        let first = batch(0..3);
        in_flight.push(Arc::clone(&first));
        first.finish(0, (Vec::new(), 1));
        first.finish(2, (Vec::new(), 3));
        assert_eq!(took(&mut in_flight, false), (vec![1, 203], 1), "one batch left running");
        assert_eq!(took(&mut in_flight, false), (vec![], 1), "nothing taken twice");
        first.finish(1, (Vec::new(), 2));
        assert_eq!(took(&mut in_flight, false), (vec![102], 0));
        assert!(in_flight.is_empty());
    }

    #[test]
    fn a_second_follow_before_a_take_loses_no_chunk() {
        // Two frames' follows with no take between them: both batches stay, oldest first.
        let mut in_flight = InFlight::default();
        let (first, second) = (batch(0..2), batch(5..6));
        in_flight.push(Arc::clone(&first));
        in_flight.push(Arc::clone(&second));
        second.finish(0, (Vec::new(), 7));
        first.finish(1, (Vec::new(), 4));
        first.finish(0, (Vec::new(), 1));
        assert_eq!(took(&mut in_flight, false), (vec![1, 104, 507], 0));
        assert!(in_flight.is_empty());
    }

    #[test]
    fn a_waiting_take_waits_for_every_chunk_on_the_pool() {
        let mut in_flight = InFlight::default();
        let running = batch(0..2);
        in_flight.push(Arc::clone(&running));
        running.finish(0, (Vec::new(), 1));
        let finisher = std::thread::spawn(move || running.finish(1, (Vec::new(), 2)));
        assert_eq!(took(&mut in_flight, true), (vec![1, 102], 0));
        finisher.join().expect("the finisher");
        assert!(in_flight.is_empty());
    }
}
