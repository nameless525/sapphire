//! Grass placed about the camera (M6 W15a, m6-plan §3 "Foliage as a field"): a zone's grass, in chunks of
//! [`CHUNK_SIZE`] metres a side (a scatter set's chunks), placed at run time from its foliage document rather
//! than cooked.
//!
//! A chunk's clumps are [`super::place_grass`]'s for each grass rule, in the rules' order, over the chunk's square
//! ([`chunk_region`]): every candidate is keyed by its rule and its lattice square of the zone's space, never by
//! the chunk, the cell, the ring or what was placed before, so a chunk is the same however and whenever it's
//! reached, and on however many threads. Where the zone has terrain, a plant stands on its height field
//! ([`terrain_point`], the simulation's own `height_at`, so a clump stands where a character's feet do) and the
//! tile's cover says how dense its grass is ([`TileCover`]); a zone's colliders aren't ground here (the cook's
//! collider ground is the cooker's), so grass grows on terrain alone.
//!
//! The ring itself (which chunks, how many a frame, when one goes) is `sapphire_world::field`'s; the stage runs
//! each chunk on the jobs pool.

use super::place::{Cover, Ground, GroundPoint, Placed, Region, place_grass_limited};
use super::{CHUNK_SIZE, FoliageDocument, Surroundings};
use crate::terrain::{ArchivedCookedTerrainField, ArchivedTerrainTile, CookedTerrainField};

/// The most clumps one chunk may hold: four grass rules' worth of a full chunk at the densest grass the
/// document allows (256 m² at [`MAX_GRASS_PER_M2`](super::MAX_GRASS_PER_M2), 64 a m², is 16,384 a rule). A
/// chunk stops here at full density, before thinning for the tier.
pub const MAX_CHUNK_CLUMPS: usize = 1 << 16;

/// The chunk `(x, z)`'s square: `x · 16` to `(x + 1) · 16` metres in X, likewise in Z, as
/// [`chunk_of`](super::chunk_of) finds a root's.
#[must_use]
pub fn chunk_region([x, z]: [i32; 2]) -> Region {
    let min = [x as f32 * CHUNK_SIZE, z as f32 * CHUNK_SIZE];
    Region { min, max: [min[0] + CHUNK_SIZE, min[1] + CHUNK_SIZE] }
}

/// Into `out`, cleared first, every clump `foliage`'s grass rules place in chunk `chunk` of a zone `around` it,
/// on `ground` and `cover`, rule after rule. `near` holds what its rules placed over the chunk's square grown by
/// [`grass_reach`](super::grass_reach). `share` is how much of the grass the tier grows (M6 G11, 1 for all of it):
/// each candidate's chance, at most 1, times it, so a thinner tier's clumps are among a denser one's, each where it
/// stands there. `foliage` must be [checked](FoliageDocument::check). See the [module docs](self).
#[allow(clippy::too_many_arguments)]
pub fn place_grass_chunk(
    foliage: &FoliageDocument,
    ground: &impl Ground,
    cover: &impl Cover,
    around: &Surroundings,
    chunk: [i32; 2],
    share: f32,
    near: &[Placed],
    out: &mut Vec<Placed>,
) {
    out.clear();
    let region = chunk_region(chunk);
    // Skip ground tests for thinned candidates whenever even the full lattice fits. Include
    // the partial squares at both edges and the previous square for rounded boundary points.
    let side_bound = (CHUNK_SIZE * super::MAX_GRASS_PER_M2.sqrt()).ceil() as usize + 3;
    let limited = foliage.grass.len() > MAX_CHUNK_CLUMPS / (side_bound * side_bound);
    let mut left = MAX_CHUNK_CLUMPS;
    for rule in 0..foliage.grass.len() {
        place_grass_limited(
            foliage,
            rule,
            ground,
            cover,
            around,
            region,
            share,
            near,
            out,
            limited.then_some(&mut left),
        );
        if left == 0 {
            break;
        }
    }
}

/// A terrain's ground at `(x, z)` from `height_at`, its field of samples `spacing` apart: its height there, and a
/// normal from its heights a sample to each side. At a hole or edge use a one-sided difference
/// where possible and zero slope on an axis with neither neighbour. `None` in a hole or off the field. The cook's plants and the ring's stand by
/// the same sums.
pub fn terrain_point(
    spacing: f32,
    height_at: impl Fn(f32, f32) -> Option<f32>,
    x: f32,
    z: f32,
) -> Option<GroundPoint> {
    let height = height_at(x, z)?;
    let difference = |minus: Option<f32>, plus: Option<f32>| match (minus, plus) {
        (Some(a), Some(b)) => a - b,
        (Some(a), None) => 2.0 * (a - height),
        (None, Some(b)) => 2.0 * (height - b),
        (None, None) => 0.0,
    };
    let dx = difference(height_at(x - spacing, z), height_at(x + spacing, z));
    let dz = difference(height_at(x, z - spacing), height_at(x, z + spacing));
    Some(GroundPoint { height, normal: [dx, 2.0 * spacing, dz] })
}

impl Ground for CookedTerrainField {
    fn height(&self, x: f32, z: f32) -> Option<f32> {
        self.height_at(x, z)
    }

    fn at(&self, x: f32, z: f32) -> Option<GroundPoint> {
        terrain_point(self.spacing, |x, z| self.height_at(x, z), x, z)
    }
}

impl Ground for ArchivedCookedTerrainField {
    fn height(&self, x: f32, z: f32) -> Option<f32> {
        self.height_at(x, z)
    }

    fn at(&self, x: f32, z: f32) -> Option<GroundPoint> {
        terrain_point(self.spacing.to_native(), |x, z| self.height_at(x, z), x, z)
    }
}

/// A terrain's cover, read from its cooked tiles ([`ArchivedTerrainTile::cover`]): the sample nearest a point,
/// in the tile of the cell it's in. A point in a cell with no tile has none ([`Cover`]'s `None`), so its grass
/// grows by its layers' outlines.
pub struct TileCover<T> {
    cell_size: f32,
    /// Each tile by its cell, ascending.
    tiles: Vec<([i32; 2], T)>,
}

impl<T: AsRef<ArchivedTerrainTile>> TileCover<T> {
    /// The cover of `tiles`, each its cell's, on a grid of `cell_size` metres.
    pub fn new(cell_size: f32, tiles: impl IntoIterator<Item = T>) -> Self {
        let mut tiles: Vec<([i32; 2], T)> = tiles
            .into_iter()
            .map(|tile| {
                let coord = tile.as_ref().coord.each_ref().map(|value| value.to_native());
                (coord, tile)
            })
            .collect();
        tiles.sort_by_key(|(coord, _)| *coord);
        tiles.dedup_by_key(|(coord, _)| *coord);
        Self { cell_size, tiles }
    }
}

impl<T: AsRef<ArchivedTerrainTile>> Cover for TileCover<T> {
    fn at(&self, x: f32, z: f32) -> Option<[u8; 2]> {
        if !x.is_finite() || !z.is_finite() {
            return None;
        }
        let cell = [(x / self.cell_size).floor() as i32, (z / self.cell_size).floor() as i32];
        let index = self.tiles.binary_search_by_key(&cell, |(coord, _)| *coord).ok()?;
        let tile = self.tiles[index].1.as_ref();
        let (side, spacing) = (tile.side.to_native(), tile.spacing.to_native());
        let sample = |at: f32, corner: i32| {
            let local = (at - corner as f32 * self.cell_size) / spacing;
            (local.round().max(0.0) as u32).min(side - 1)
        };
        let (i, j) = (sample(x, cell[0]), sample(z, cell[1]));
        tile.cover.get((j * side + i) as usize).copied()
    }
}

impl AsRef<ArchivedTerrainTile> for ArchivedTerrainTile {
    fn as_ref(&self) -> &ArchivedTerrainTile {
        self
    }
}
