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
//!   places nothing. It keeps the tiles' bytes it was made from.
//! - **A live terrain push** (M6 W14c, a `dev` build's live link) hands the ring the cells it laid
//!   (`ZoneGrass::terrain_pushed`, `crate::terrain::PushedGround`): a chunk started from then on stands on the
//!   pushed cells' heights and grows by their cover, and every chunk whose ground they changed is placed again
//!   (`GrassRing::again`), at once if the bed is made, forgetting what one still on the pool places on the old
//!   ground; the field keeps a placed chunk's plants until its new ones replace them. A cooked pack landing while
//!   the game runs makes the bed again from the new tiles and places every chunk held again on it (M6 W14d,
//!   `ZoneGrass::terrain_reloaded`), and so does a later version of the zone itself.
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
    CHUNK_SIZE, Cover, FoliageDocument, Ground, GroundPoint, Placed, Region, ScatterInstance, Surroundings,
    TileCover, chunk_region, grass_reach, place_grass_chunk, terrain_point,
};
use sapphire_zone::terrain::{ArchivedTerrainTile, TerrainTile};
use sapphire_zone::{Foliage, Zone};

use crate::LOG_TARGET;
use crate::terrain::PushedGround;

/// Where a live push's re-placing of grass is logged, at debug (M6 W14c): a target of its own, so a test can turn it
/// on (`SAPPHIRE_LOG=info,sapphire::stage::grass_push=debug`) without the stage's every debug line.
pub(crate) const PUSH_LOG_TARGET: &str = "sapphire::stage::grass_push";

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

    /// Chunk `chunk`'s clumps, among `near`, `share` of them (the tier's), into `out`: on the cells `pushed` holds as
    /// the pushes left them.
    fn place(
        &self,
        chunk: [i32; 2],
        share: f32,
        pushed: &PushedGround,
        near: &[Placed],
        out: &mut Vec<Placed>,
    ) {
        match self.zone.view().simulation.terrain.as_ref() {
            Some(field) => {
                let cooked = |x: f32, z: f32| field.height_at(x, z);
                let ground = (field.spacing.to_native(), cooked, &self.cover);
                place_on(&self.foliage, ground, pushed, &self.around, (chunk, share), near, out);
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

struct GrassGround<F> {
    spacing: f32,
    height_at: F,
}

impl<F: Fn(f32, f32) -> Option<f32>> Ground for GrassGround<F> {
    fn at(&self, x: f32, z: f32) -> Option<GroundPoint> {
        terrain_point(self.spacing, &self.height_at, x, z)
    }
    fn height(&self, x: f32, z: f32) -> Option<f32> {
        (self.height_at)(x, z)
    }
}

/// Chunk `chunk`'s clumps of `foliage`'s grass, `share` of them, among `near` into `out`, on the cook's ground
/// (`spacing` metres between its field's samples, `cooked` its height at a point, `cover` its tiles' cover) where
/// `pushed` holds no cell, and on the pushed cells' heights and cover where it does (M6 W14c), by the same arithmetic.
fn place_on(
    foliage: &FoliageDocument,
    (spacing, cooked, cover): (f32, impl Fn(f32, f32) -> Option<f32>, &impl Cover),
    pushed: &PushedGround,
    around: &Surroundings,
    (chunk, share): ([i32; 2], f32),
    near: &[Placed],
    out: &mut Vec<Placed>,
) {
    let height_at = |x: f32, z: f32| pushed.height_at(x, z).unwrap_or_else(|| cooked(x, z));
    let ground = GrassGround { spacing, height_at };
    let cover = |x: f32, z: f32| pushed.cover_at(x, z).or_else(|| cover.at(x, z));
    place_grass_chunk(foliage, &ground, &cover, around, chunk, share, near, out);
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
    /// Placed on ground a live push has since changed (M6 W14c): whatever it places is never handed over.
    Forgotten,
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

    /// A panicking job must still release a waiting take. Discard any partial placement.
    fn place(&self, slot: usize, place: impl FnOnce(&mut Vec<Placed>)) {
        let stopwatch = Stopwatch::start();
        let mut out = Vec::new();
        let failed = std::panic::catch_unwind(AssertUnwindSafe(|| place(&mut out))).is_err();
        if failed {
            out.clear();
        }
        let micros = u32::try_from(stopwatch.elapsed().as_micros()).unwrap_or(u32::MAX);
        self.finish(slot, (out, micros));
        if failed {
            tracing::warn!(target: LOG_TARGET, chunk = ?self.chunks[slot], "grass placement job panicked, leaving the chunk empty");
        }
    }

    /// Hands chunk `slot` its `done`, from the pool.
    fn finish(&self, slot: usize, done: Done) {
        let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        if !matches!(slots[slot], Slot::Forgotten) {
            slots[slot] = Slot::Done(done);
        }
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
                    // Kept so its job, if still running, never hands it over later.
                    Slot::Forgotten => *slot = Slot::Forgotten,
                }
            }
            running += u32::from(left);
            left
        });
        running
    }

    /// Dropped in the ring's BTreeMap order. Cancel a job before returning
    /// to its coordinate could claim its plants as the replacement's.
    fn drop_chunks(&self, dropped: &[[i32; 2]]) {
        if !dropped.is_empty() {
            self.forget(|chunk| dropped.binary_search(&chunk).is_ok());
        }
    }

    /// Forgets each chunk `which` picks that isn't yet handed over (M6 W14c: the ground under it changed): a take
    /// never hands its plants over, and a waiting take doesn't wait for it.
    fn forget(&self, which: impl Fn([i32; 2]) -> bool) {
        for batch in &self.batches {
            let mut slots = batch.slots.lock().unwrap_or_else(PoisonError::into_inner);
            for (chunk, slot) in batch.chunks.iter().zip(slots.iter_mut()) {
                if which(*chunk) && matches!(slot, Slot::Running | Slot::Done(_)) {
                    *slot = Slot::Forgotten;
                }
            }
            batch.finished.notify_all();
        }
    }
}

/// The tier's grass ring, as a follow takes it ([`ZoneGrass::follow`]).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Ring {
    /// How far from the eye grass is placed, in metres: 0 for none.
    pub radius: f32,
    /// The most chunks started a frame.
    pub budget: u32,
    /// How much of the grass the tier grows, in percent (M6 G11, `FieldSettings::grass_density`).
    pub density: u32,
}

/// The zone on stage's grass: see the [module docs](self).
#[derive(Default)]
pub(crate) struct ZoneGrass {
    ring: GrassRing,
    /// The zone's bed: `None` until it's made, `Some(None)` for a zone that grows no grass.
    bed: Option<Option<Arc<GrassBed>>>,
    /// The zone's generation its bed is made from.
    zone_version: u32,
    /// The cell size of the zone's grid its chunks went to `cells` by, the last bed's.
    cell_size: f32,
    /// The bed on its way from a job, until it's made.
    making: Option<mpsc::Receiver<Option<GrassBed>>>,
    batches: InFlight,
    /// Wait at a take for every chunk still on the pool: [`crate::Content::set_grass_waits`].
    waits: bool,
    /// The eye has been followed since the zone came: the ring knows what it wants.
    followed: bool,
    /// The cells brushes pushed live (M6 W14c), which each chunk started from here on is placed on.
    pushed: Arc<PushedGround>,
    /// The cells a push changed since the last follow, whose chunks it places again.
    again: Vec<[i32; 2]>,
    /// The chunks pushes marked to be placed again, over every zone it's held (R9, M6 W14d), for the dev overlay.
    placed_again: u32,
    /// How much of the grass the tier grows, in percent ([`Ring::density`], M6 G11): the last follow's.
    density: u32,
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
        self.pushed = Arc::default();
        self.again.clear();
        (self.micros, self.wait_micros, self.late) = (0, 0, 0);
    }

    /// A live push laid `cells` on the zone's terrain (M6 W14c), which `pushed` now holds with every cell pushed
    /// before: each chunk whose ground they change, started or placed, is marked to be placed again at once if the
    /// zone's bed is made (else at the follow that makes it), so no take hands over what a chunk still on the pool
    /// places on the old ground; the field keeps a placed chunk's plants until its new ones come.
    #[cfg(any(feature = "dev", feature = "tools"))]
    pub(crate) fn terrain_pushed(&mut self, pushed: PushedGround, cells: &[[i32; 2]]) {
        self.pushed = Arc::new(pushed);
        for cell in cells {
            if !self.again.contains(cell) {
                self.again.push(*cell);
            }
        }
        if let Some(Some(bed)) = &self.bed {
            let bed = Arc::clone(bed);
            self.place_again(&bed);
        }
    }

    /// Only chunks whose placement can read the recooked set need another pass.
    pub(crate) fn scatter_reloaded(&mut self, cell: [i32; 2]) {
        let Some(Some(bed)) = &self.bed else { return };
        if bed.reach > 0.0 {
            let touched =
                |chunk| bed.cells_meeting(chunk_region(chunk).grown(bed.reach)).any(|at| at == cell);
            self.ring.again(touched);
            self.batches.forget(touched);
        }
    }

    /// A later version of the zone's terrain landed (a cooked pack hot-reloaded as the game runs, M6 W14d): the bed,
    /// which holds the tiles' bytes it was made from, is made again from the new ones at the next follow, the pushed
    /// cells still laid over them, and every chunk held is placed again on it, what one still on the pool places on
    /// the old ground forgotten; the field keeps a placed chunk's plants until its new ones come. With no bed made
    /// or on its way, nothing changes: the bed asked for later reads the new tiles anyway.
    pub(crate) fn terrain_reloaded(&mut self) {
        if self.bed.is_none() && self.making.is_none() {
            return;
        }
        self.bed = None;
        self.making = None;
        let marked = self.ring.again(|_| true);
        self.batches.forget(|_| true);
        tracing::debug!(target: PUSH_LOG_TARGET, chunks = marked, "a later terrain makes the grass again");
    }

    /// A later version of the zone itself landed: its grass is made again from it, as from a later terrain's
    /// ([`Self::terrain_reloaded`]). On a grid of another size the chunks lie in other cells, so what's placed goes,
    /// the bed it was placed by gone already where the terrain's new tiles landed first.
    fn zone_reloaded(&mut self, server: &AssetServer, zone: &Handle<Zone>, cells: &mut FieldCells) {
        let cell_size = server.get(zone).map(|zone| zone.presentation.cell_size.to_native());
        if self.followed && cell_size.is_some_and(|size| size != self.cell_size) {
            cells.clear_grass();
            self.foliage_reloaded();
        } else {
            self.terrain_reloaded();
        }
    }

    /// A later version of the zone's foliage landed: the grass starts over, from a bed of its rules made at the next
    /// follow, with the pushed cells still laid over the ground.
    pub(crate) fn foliage_reloaded(&mut self) {
        let pushed = std::mem::take(&mut self.pushed);
        self.clear();
        self.pushed = pushed;
    }

    /// Marks the chunks whose ground the cells pushed since the last follow change to be placed again: every chunk
    /// whose square, grown by a sample (a plant's normal reads its neighbours), meets one of them. Says how many at
    /// debug, on [`PUSH_LOG_TARGET`].
    fn place_again(&mut self, bed: &GrassBed) {
        if self.again.is_empty() {
            return;
        }
        let cells = std::mem::take(&mut self.again);
        let reach = self.pushed.spacing();
        let touched = |chunk: [i32; 2]| {
            bed.cells_meeting(chunk_region(chunk).grown(reach)).any(|cell| cells.contains(&cell))
        };
        let marked = self.ring.again(touched);
        self.placed_again = self.placed_again.saturating_add(marked);
        self.batches.forget(touched);
        tracing::debug!(target: PUSH_LOG_TARGET, cells = cells.len(), chunks = marked, "a terrain push places grass again");
    }

    /// The chunks live terrain pushes marked to be placed again since the stage began, over every zone (R9).
    #[cfg(feature = "dev")]
    pub(crate) fn placed_again(&self) -> u32 {
        self.placed_again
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
    /// the pool, of the ring's share of the grass: a tier that grows another share places every chunk again. Makes the
    /// zone's bed first, once its foliage's kinds are in the field (`kinds_set`) and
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
        Ring { radius, budget, density }: Ring,
    ) {
        if !kinds_set {
            return;
        }
        // A recooked zone may plan other cells, and lay its terrain, water and splines elsewhere.
        let version = server.generation(zone);
        if std::mem::replace(&mut self.zone_version, version) != version {
            self.zone_reloaded(server, zone, cells);
        }
        if self.bed.is_none() && !self.make_bed(server, (zone, foliage, tiles)) {
            return;
        }
        let Some(Some(bed)) = &self.bed else { return };
        let bed = Arc::clone(bed);
        self.place_again(&bed);
        if std::mem::replace(&mut self.density, density) != density {
            self.ring.again(|_| true);
            self.batches.forget(|_| true);
        }
        (self.offset, self.cell_size) = (offset, bed.cell_size);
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
        self.batches.drop_chunks(&self.dropped);
        for &chunk in &self.dropped {
            cells.remove_grass(bed.cell_of(chunk), chunk);
        }
        if self.start.is_empty() {
            return;
        }
        let batch = Arc::new(Batch::new(self.start.clone()));
        for (slot, &chunk) in self.start.iter().enumerate() {
            let near = if bed.reach > 0.0 { near(&bed, cells, chunk, offset) } else { Vec::new() };
            let (bed, batch, pushed) = (Arc::clone(&bed), Arc::clone(&batch), Arc::clone(&self.pushed));
            sapphire_jobs::spawn_async(move || {
                batch.place(slot, |out| bed.place(chunk, density as f32 / 100.0, &pushed, &near, out));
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
        if made.is_none() {
            tracing::warn!(target: LOG_TARGET, zone = %zone.id(), "grass bed job ended without a result, leaving the zone without grass");
        }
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
    fn failed_grass_jobs_release_waiters_with_empty_results() {
        use sapphire_assets::{AssetBudgets, MemoryPackSource};
        use sapphire_synthetic_zone::SyntheticZone;

        let work = batch(1..2);
        let mut pending = InFlight::default();
        pending.push(Arc::clone(&work));
        sapphire_jobs::spawn_async(move || work.place(0, |_| panic!("placement failed")));
        let mut empty = false;
        assert_eq!(
            pending.take(true, |chunk, (plants, _)| {
                assert_eq!(chunk, [1, 0]);
                empty = plants.is_empty();
            }),
            0
        );
        assert!(empty && pending.is_empty());

        let source = MemoryPackSource::new();
        source.insert("plain", SyntheticZone::SMALL.pack(vec![]).unwrap());
        let mut server = AssetServer::new(source, AssetBudgets::UNLIMITED);
        server.mount_now("plain").unwrap();
        let zone = server.load::<Zone>(SyntheticZone::id()).unwrap();
        for failed in [false, true] {
            let (sender, receiver) = mpsc::sync_channel(1);
            let mut grass = ZoneGrass { making: Some(receiver), waits: true, ..ZoneGrass::default() };
            sapphire_jobs::spawn_async(move || {
                if !failed {
                    let _ = sender.send(None);
                }
            });
            assert!(grass.make_bed(&server, (&zone, None, &[])));
            assert!(grass.settled());
        }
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
    fn returning_to_a_dropped_coordinate_takes_only_the_new_job() {
        let mut in_flight = InFlight::default();
        let old = batch(0..1);
        let new = batch(0..1);
        in_flight.push(Arc::clone(&old));
        in_flight.drop_chunks(&old.chunks);
        in_flight.push(Arc::clone(&new));
        old.finish(0, (Vec::new(), 1));
        assert_eq!(took(&mut in_flight, false), (vec![], 1));
        new.finish(0, (Vec::new(), 2));
        assert_eq!(took(&mut in_flight, false), (vec![2], 0));
    }

    /// M6 W14c: a chunk placed on ground a push has since changed is forgotten, done or still running: a take never
    /// hands it over, even once its job finishes, and a waiting take doesn't wait for it.
    #[test]
    fn a_forgotten_chunk_is_never_handed_over() {
        let mut in_flight = InFlight::default();
        let first = batch(0..3);
        in_flight.push(Arc::clone(&first));
        first.finish(0, (Vec::new(), 1));
        in_flight.forget(|chunk| chunk[0] < 2);
        first.finish(2, (Vec::new(), 3));
        assert_eq!(took(&mut in_flight, true), (vec![203], 0), "chunk 1 still running, but forgotten");
        first.finish(1, (Vec::new(), 2));
        assert!(in_flight.is_empty());
        let second = batch(0..2);
        in_flight.push(Arc::clone(&second));
        in_flight.forget(|chunk| chunk[0] == 0);
        assert_eq!(took(&mut in_flight, false), (vec![], 1), "chunk 1 still running");
        second.finish(0, (Vec::new(), 5));
        second.finish(1, (Vec::new(), 6));
        assert_eq!(took(&mut in_flight, false), (vec![106], 0), "chunk 0's late plants never come");
    }

    /// M6 W14c (line 42's review): grass on a cell a live push laid stands on its heights and grows by its cover,
    /// where the cook's tiles had it bare and flat; the cells no push laid stay the cook's.
    #[cfg(feature = "dev")]
    #[test]
    fn grass_stands_on_the_pushed_cells_and_grows_by_their_cover() {
        use sapphire_render::terrain::TerrainShape;
        use sapphire_zone::terrain::{Control, TileFile};

        let foliage = FoliageDocument::of_grass(
            r#"(type: "sapphire::zone::FoliageDocument", version: 2, data: (
                kinds: [(name: "clump", model: Cover("4c1d9e2a-7b3f-4a8e-9d6c-2e5f8a1b3c47"))],
                layers: [(name: "meadow", outlines: [[(0.0, 0.0), (32.0, 0.0), (32.0, 16.0), (0.0, 16.0)]])],
                grass: [(name: "floor", kind: "clump", on: ["meadow"], per_m2: 2.0)]))"#,
        )
        .expect("reads")
        .expect("it has grass");
        // Two 16 m cells, a chunk each: the cook's flat at 0 m and bare.
        let shape = TerrainShape {
            first: [0, 0],
            cells: [2, 1],
            cell_size: 16.0,
            spacing: 1.0,
            height_min: 0.0,
            height_max: 100.0,
        };
        let cooked = |_: f32, _: f32| Some(0.0);
        let bare = |_: f32, _: f32| Some([0, 0]);
        let place = |pushed: &PushedGround, chunk: [i32; 2]| {
            let mut out = Vec::new();
            place_on(
                &foliage,
                (1.0, cooked, &bare),
                pushed,
                &Surroundings::default(),
                (chunk, 1.0),
                &[],
                &mut out,
            );
            out
        };
        let none = PushedGround::default();
        assert!(place(&none, [0, 0]).is_empty() && place(&none, [1, 0]).is_empty(), "the cook's is bare");
        // A push covers cell (1, 0) with the meadow whole, and raises it to 50 m.
        let mut pushed = PushedGround::default();
        let raised = TileFile::filled(17, Control::default(), [255; 4], u16::MAX / 2, [255, 0]);
        pushed.lay([1, 0], &raised, &shape);
        let grown = place(&pushed, [1, 0]);
        assert!(grown.len() > 100, "{} clumps", grown.len());
        assert!(
            grown.iter().all(|plant| (plant.instance.position[1] - 50.0).abs() < 0.01),
            "on the pushed heights"
        );
        assert!(place(&pushed, [0, 0]).is_empty(), "the cell no push laid stays bare");
    }

    /// M6 W14d: a later version of the terrain (a cooked pack hot-reloaded) makes the bed again at the next follow
    /// and places every chunk the ring holds again; with no bed made or on its way, it changes nothing.
    #[test]
    fn a_later_terrain_makes_the_bed_again_and_places_every_chunk_again() {
        let mut grass = ZoneGrass::default();
        grass.terrain_reloaded();
        assert!(grass.bed.is_none() && grass.making.is_none());
        grass.bed = Some(None);
        let (mut start, mut dropped) = (Vec::new(), Vec::new());
        grass.ring.follow([0.0, 0.0], 40.0, 1_000, |_| true, &mut start, &mut dropped);
        assert!(start.len() > 4, "{} chunks", start.len());
        let mut again = Vec::new();
        grass.ring.follow([0.0, 0.0], 40.0, 1_000, |_| true, &mut again, &mut dropped);
        assert!(again.is_empty(), "every chunk held");
        grass.terrain_reloaded();
        assert!(grass.bed.is_none(), "made again at the next follow");
        grass.ring.follow([0.0, 0.0], 40.0, 1_000, |_| true, &mut again, &mut dropped);
        again.sort_unstable();
        start.sort_unstable();
        assert_eq!(again, start, "every chunk placed again");
    }

    /// Every clump of `cells`' changed cells since the last flush, by cell: where each stands, by its bits.
    fn flushed(cells: &mut FieldCells) -> std::collections::BTreeMap<[i32; 2], Vec<[u32; 3]>> {
        use sapphire_world::field::FieldChange;
        let mut changed = std::collections::BTreeMap::new();
        cells.flush(|change| match change {
            FieldChange::Place { coord, plants, .. } => {
                let mut at: Vec<_> = plants.iter().map(|plant| plant.position.map(f32::to_bits)).collect();
                at.sort_unstable();
                changed.insert(coord, at);
            }
            FieldChange::Remove { coord } => {
                changed.insert(coord, Vec::new());
            }
        });
        changed
    }

    /// The whole ring on a small terrain of 4 by 4 cells, a chunk each (owed since line 42, M6 G8): the chunks about
    /// the eye are placed and no other, each holding what `place_grass_chunk` places there, none where the tiles'
    /// cover is bare; and a live push places again the chunks whose ground it changed and no other.
    #[test]
    fn the_ring_places_a_terrains_chunks_and_a_push_places_again_only_its_own() {
        use sapphire_assets::pack::{Codec, PackAsset, write_pack};
        use sapphire_assets::{AssetBudgets, AssetId, AssetKind, MemoryPackSource};
        use sapphire_zone::terrain::{
            Control, CookedTerrainCell, CookedTerrainField, CookedZoneTerrain, TileFile, field_cell,
        };
        use sapphire_zone::{CellCoord, ZoneDocument};

        const ZONE: AssetId = AssetId::from_bytes([0x61; 16]);
        const FOLIAGE: AssetId = AssetId::from_bytes([0x62; 16]);
        let document = FoliageDocument::from_ron(
            r#"(type: "sapphire::zone::FoliageDocument", version: 5, data: (
                kinds: [(name: "clump", model: Cover("4c1d9e2a-7b3f-4a8e-9d6c-2e5f8a1b3c47"))],
                layers: [(name: "meadow", outlines: [[(0.0, 0.0), (64.0, 0.0), (64.0, 64.0), (0.0, 64.0)]])],
                grass: [(name: "floor", kind: "clump", on: ["meadow"], per_m2: 2.0)]))"#,
        )
        .expect("reads");
        let mut zone_document = ZoneDocument::from_ron(
            r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (
                grid: (cell_size: 16.0),
                spawners: [(name: "start", position: (1.0, 0.0, 1.0), spawns: "player")]))"#,
        )
        .expect("parses")
        .cook(sapphire_zone::ZoneGeometry::default())
        .expect("cooks");
        // Flat at 10 m, a meadow but for the last row of cells, which is bare.
        let coords: Vec<CellCoord> = (0..4).flat_map(|x| (0..4).map(move |z| CellCoord { x, z })).collect();
        let file = |coord: CellCoord| {
            let cover = if coord.z == 3 { [0, 0] } else { [255, 0] };
            TileFile::filled(17, Control::default(), [255; 4], 6_554, cover)
        };
        let field_of = |height: u16| {
            let cell = |&coord: &CellCoord| {
                let mut file = file(coord);
                file.heights.fill(height);
                field_cell(coord, &file)
            };
            CookedTerrainField {
                spacing: 1.0,
                side: 17,
                height_min: 0.0,
                height_max: 100.0,
                cells: coords.iter().map(cell).collect(),
            }
        };
        let field = field_of(6_554);
        let tile_id = |coord: CellCoord| ZONE.sub_asset(&format!("{}.{}", coord.x, coord.z));
        let drawn =
            |&coord: &CellCoord| CookedTerrainCell { coord: [coord.x, coord.z], tile: tile_id(coord) };
        zone_document.presentation.terrain = Some(CookedZoneTerrain {
            layers: AssetId::from_bytes([0x63; 16]),
            spacing: field.spacing,
            side: field.side,
            height_min: field.height_min,
            height_max: field.height_max,
            cells: coords.iter().map(drawn).collect(),
        });
        zone_document.simulation.terrain = Some(field);
        let encode = |id, kind, bytes: &[u8]| {
            PackAsset::encode(id, kind, Codec::None, bytes, Vec::new(), 1).expect("encoded")
        };
        let cooked = document.cook(FOLIAGE, |_| Vec::new()).expect("cooks");
        let pack_with = |zone: &Zone, file: &dyn Fn(CellCoord) -> TileFile| {
            let mut assets = vec![
                encode(ZONE, AssetKind::Zone, &zone.to_cooked().expect("cooked")),
                encode(FOLIAGE, AssetKind::Foliage, &cooked.to_cooked().expect("cooked")),
            ];
            for &coord in &coords {
                let tile = TerrainTile::of(coord, file(coord), 1, [0.0, 100.0], None);
                assets.push(encode(
                    tile_id(coord),
                    AssetKind::TerrainTile,
                    &tile.to_cooked().expect("cooked"),
                ));
            }
            write_pack(assets).expect("a pack")
        };
        let pack = |zone: &Zone| pack_with(zone, &file);
        let source = Arc::new(MemoryPackSource::new());
        source.insert("hills", pack(&zone_document));
        let mut server = AssetServer::new(source.clone(), AssetBudgets::UNLIMITED);
        server.mount_now("hills").expect("mounted");
        let zone: Handle<Zone> = server.load(ZONE).expect("there");
        let foliage: Handle<Foliage> = server.load(FOLIAGE).expect("there");
        let tiles: Vec<Handle<TerrainTile>> =
            coords.iter().map(|&coord| server.load(tile_id(coord)).expect("there")).collect();
        server.finish(&zone, |_| Ok(())).expect("loads");
        server.finish(&foliage, |_| Ok(())).expect("loads");
        for tile in &tiles {
            server.finish(tile, |_| Ok(())).expect("loads");
        }

        // Where a chunk's clumps stand, placed on its own on flat covered ground.
        let placed = |chunk: [i32; 2]| {
            let ground = |x: f32, z: f32| terrain_point(1.0, |_, _| Some(10.0), x, z);
            let cover = |_: f32, _: f32| Some([255, 0]);
            let mut out = Vec::new();
            place_grass_chunk(
                &document,
                &ground,
                &cover,
                &Surroundings::default(),
                chunk,
                1.0,
                &[],
                &mut out,
            );
            let mut at: Vec<_> = out.iter().map(|clump| clump.instance.position).collect();
            at.sort_unstable_by_key(|at| at.map(f32::to_bits));
            at
        };
        let (mut grass, mut cells) = (ZoneGrass::default(), FieldCells::default());
        grass.set_waits(true);
        let follow = |server: &AssetServer, grass: &mut ZoneGrass, cells: &mut FieldCells| {
            let parts = (&zone, Some(&foliage), &tiles[..]);
            let ring = Ring { radius: 20.0, budget: 1_000, density: 100 };
            grass.follow(server, parts, true, cells, [32.0, 32.0], [0.0; 3], ring);
            grass.take_placed(cells);
            assert!(grass.settled(), "every chunk about the eye is in");
            flushed(cells)
        };
        let first = follow(&server, &mut grass, &mut cells);
        // The corners' chunks are past 20 m of the middle, and the last row's hold nothing.
        let about: Vec<[i32; 2]> = (coords.iter().map(|coord| [coord.x, coord.z]))
            .filter(|[x, z]| !([0, 3].contains(x) && [0, 3].contains(z)) && *z != 3)
            .collect();
        assert_eq!(first.keys().copied().collect::<Vec<_>>(), about, "the chunks about the eye");
        for (chunk, clumps) in &first {
            let alone = placed(*chunk);
            assert!(clumps.len() > 100, "{chunk:?}: {} clumps", clumps.len());
            assert_eq!(clumps.len(), alone.len(), "{chunk:?}");
            for (clump, alone) in clumps.iter().zip(&alone) {
                let [x, y, z] = clump.map(f32::from_bits);
                assert_eq!([x, z], [alone[0], alone[2]], "{chunk:?}: where the chunk placed alone has it");
                assert!((y - 10.0).abs() < 0.01, "on the ground: {y}");
            }
        }
        assert!(
            follow(&server, &mut grass, &mut cells).is_empty(),
            "nothing moved, so nothing is placed again"
        );

        // A recook of the zone alone lays its field elsewhere, its tiles as they were.
        zone_document.simulation.terrain = Some(field_of(20_000));
        source.insert("hills", pack(&zone_document));
        server.remount("hills").expect("a new cook");
        while server.generation(&zone) == 0 {
            server.update();
            server.wait(std::time::Duration::from_millis(1));
        }
        let moved = follow(&server, &mut grass, &mut cells);
        assert_eq!(moved.keys().copied().collect::<Vec<_>>(), about, "every chunk placed again");
        let height = 20_000.0 / 65_535.0 * 100.0;
        let on_it = |at: &[u32; 3]| (f32::from_bits(at[1]) - height).abs() < 0.01;
        assert!(moved.values().flatten().all(on_it), "on the recooked field");

        #[cfg(feature = "dev")]
        {
            // A push raises cell (2, 1) to 50 m and covers it half as thickly.
            let shape = sapphire_render::terrain::TerrainShape {
                first: [0, 0],
                cells: [4, 4],
                cell_size: 16.0,
                spacing: 1.0,
                height_min: 0.0,
                height_max: 100.0,
            };
            let raised = TileFile::filled(17, Control::default(), [255; 4], u16::MAX / 2, [128, 0]);
            let mut pushed = PushedGround::default();
            pushed.lay([2, 1], &raised, &shape);
            grass.terrain_pushed(pushed, &[[2, 1]]);
            let again = follow(&server, &mut grass, &mut cells);
            // Its own chunk and those a sample's normal reaches it from, of the ones held.
            let touched = |[x, z]: &[i32; 2]| (1..=3).contains(x) && (0..=2).contains(z);
            let expected: Vec<[i32; 2]> = about.iter().copied().filter(touched).collect();
            assert_eq!(again.keys().copied().collect::<Vec<_>>(), expected, "the push's chunks and no other");
            let was = first[&[2, 1]].len();
            let thinned = &again[&[2, 1]];
            assert!((was / 4..was * 3 / 4).contains(&thinned.len()), "{} of {was}", thinned.len());
            assert!(thinned.iter().all(|at| (f32::from_bits(at[1]) - 50.0).abs() < 0.01), "on its heights");
            for chunk in expected.iter().filter(|chunk| **chunk != [2, 1]) {
                assert_eq!(again[chunk].len(), first[chunk].len(), "{chunk:?}: its cover is as it was");
            }
        }

        // A recook on a grid of another size, its new tiles taken a frame before it: nothing stays in the old cells.
        let wide = |_: CellCoord| TileFile::filled(33, Control::default(), [255; 4], 6_554, [255, 0]);
        zone_document.presentation.cell_size = 32.0;
        zone_document.presentation.terrain.as_mut().expect("laid above").side = 33;
        zone_document.simulation.terrain = Some(CookedTerrainField {
            side: 33,
            cells: coords.iter().map(|&coord| field_cell(coord, &wide(coord))).collect(),
            ..field_of(6_554)
        });
        source.insert("hills", pack_with(&zone_document, &wide));
        server.remount("hills").expect("a new cook");
        let landed = |server: &AssetServer| {
            server.generation(&zone) == 2 && tiles.iter().all(|tile| server.generation(tile) == 1)
        };
        for _ in 0..30_000 {
            if landed(&server) {
                break;
            }
            server.update();
            server.wait(std::time::Duration::from_millis(1));
        }
        assert!(landed(&server), "the recook of another size never landed");
        grass.terrain_reloaded();
        let regrid = follow(&server, &mut grass, &mut cells);
        for cell in about.iter().filter(|[x, z]| *x > 1 || *z > 1) {
            assert_eq!(regrid.get(cell), Some(&Vec::new()), "{cell:?} is past the new grid");
        }
        assert!(regrid.values().any(|clumps| !clumps.is_empty()), "placed again in the new cells");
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
