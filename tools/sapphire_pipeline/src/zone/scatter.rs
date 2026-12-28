//! A zone's scatter sets (M6 G1a): the plants its foliage document's rules place in each cell, cooked with the
//! zone. Its grass isn't cooked: the run time places it about the camera (`sapphire_zone::foliage::ring`, M6
//! W15a), on the zone's terrain, from the document the `.sfoliage` carries.
//!
//! A zone that names `foliage` (a [`sapphire_zone::FoliageDocument`]'s sidecar ID) has a `.sscatter` for each
//! cell the document's layers reach ([`sapphire_zone::FoliageDocument::cells`]), a sub-asset of the zone
//! (`grove.scatter.2.-1.sscatter`), some perhaps empty. The `.szone` names the document and each set, outside
//! its digest. A set is [`sapphire_zone::foliage::scatter_set`] on the ground this module gives it.
//!
//! # The ground
//!
//! A plant stands on the highest face of the zone's static colliders (the `World` group, a navmesh's solids
//! less its invisible walls) under its point that faces up: [`ColliderGround`], from the cooked `.scol` the zone
//! names, which it must. Triangles are [`crate::nav::colliders_to_triangles`]'s, placed with scalar maths and
//! `det`'s sines, and a point's height and the test that it's over a triangle are `f64` products and sums of
//! them, with no root, so the ground reads the same on every architecture. A zone's drawn ground with no
//! collider under it grows nothing.
//!
//! A zone with terrain (M6 W12a) stands its plants on the higher of its colliders and its terrain's height field
//! ([`TerrainGround`], M6 G2b): the field the `.szone`'s simulation holds, read by
//! [`CookedTerrainField::height_at`], whose answer is the same on every machine, so a plant on the terrain
//! stands where a character's feet do. Its normal is the field's heights a sample either side, by plain `f32`
//! sums ([`sapphire_zone::foliage::terrain_point`], which the run time's grass stands by too). A hole grows
//! nothing where no collider is. Each tree of a kind with an impostor that stands on the field takes its card's
//! sink byte, a bound of the coarse levels' error under its root (M6 W16d, `sapphire_zone::foliage::sink`).
//!
//! # Keys
//!
//! A set's key holds its cell and the zone's grid ([`super::ZonePlan::scatter_recipe`]), the version of the
//! colliders' triangles ([`crate::nav::TRIANGULATION`]), the foliage document's bytes and the colliders' key, what
//! the navmesh reads of the terrain if it has one (its heights and holes, W12c's recipe; G2b), and of the rest of
//! the zone only what its rules keep off (M6 G1b): its splines if a rule keeps off splines, its water's shapes if
//! one keeps off water, and each piece's prefab and transform, with the prefabs' documents, and each
//! mesh instance's mesh and transform, with its cooked mesh's bytes (but a terrain tile's stand-ins: M6 G2c),
//! if one keeps off placements. So a save to a light or a spawner leaves every set alone, a save to the
//! foliage document or a moved collider recooks every set, and a moved placement recooks them only if they
//! keep off it. The zone's `.szone` holds the document's ID and its planned cells, since which cells have a
//! set is the document's to say.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use sapphire_colliders::{ColliderSet, Group};
use sapphire_zone::FoliageDocument;
use sapphire_zone::foliage::sink::TerrainSink;
use sapphire_zone::foliage::{Ground, GroundPoint, StrokeTile, Surroundings, scatter_set};
use sapphire_zone::grid::{CellCoord, Grid};
use sapphire_zone::terrain::CookedTerrainField;

use super::ZoneCookError;
use crate::cache::Stage;
use crate::nav::{self, Triangle};

/// The `.sscatter` writer. Bump the version whenever it changes output for the same document and ground, as a
/// change to placement in `sapphire_zone::foliage` does. 2: keeping off the zone (M6 G1b). 3: strokes (M6 G7).
/// 4: standing on terrain (M6 G2b). 5: no grass, which the run time places about the camera (M6 W15a).
/// 6: keeping off mesh instances, and a placement's or an instance's `rotation` (M6 G2c). 7: each impostor tree's
/// sink byte (M6 W16d). It is also the only version stage of a zone's far trees (M6 W16c), cooked by the same
/// recipe: a change to how they're gathered from the sets bumps it too. 8: one-sided terrain slopes at edges
/// and lake interiors matching the simulation.
pub const SCATTER_COOKER: Stage = Stage { name: "sscatter", version: 8 };

/// A bucket's side, in metres: the ground finds a point's triangles among its bucket's.
const BUCKET: f64 = 8.0;

/// The most buckets one triangle may span, past which the colliders are refused rather than filling memory:
/// a 4 km square at 8 m.
const MAX_BUCKETS: u64 = 1 << 18;

/// The footprint's buckets, edges included. Check both endpoints before converting to
/// integers, and the inclusive area before visiting even the first bucket.
fn buckets(low: [f64; 2], high: [f64; 2]) -> Result<impl Iterator<Item = (i64, i64)>, ZoneCookError> {
    let too_large = || ZoneCookError::invalid("colliders", "a collider spans too much ground to bucket");
    let bucket = |value: f64| {
        let at = (value / BUCKET).floor();
        if (i64::MIN as f64..i64::MAX as f64).contains(&at) { Ok(at as i64) } else { Err(too_large()) }
    };
    let (x0, z0) = (bucket(low[0])?, bucket(low[1])?);
    let (x1, z1) = (bucket(high[0])?, bucket(high[1])?);
    let width = x1.abs_diff(x0).saturating_add(1);
    let depth = z1.abs_diff(z0).saturating_add(1);
    if width.saturating_mul(depth) > MAX_BUCKETS {
        return Err(too_large());
    }
    Ok((x0..=x1).flat_map(move |x| (z0..=z1).map(move |z| (x, z))))
}

/// The zone's static colliders as ground: their faces that look up, by the buckets their footprints meet.
pub struct ColliderGround {
    triangles: Vec<[[f64; 3]; 3]>,
    /// Each bucket's triangles, by index, ascending.
    buckets: BTreeMap<(i64, i64), Vec<u32>>,
    /// The closed solids among them (boxes, spheres' and capsules' prisms; not meshes, which have no underside),
    /// each its footprint's bounds and all its faces: what water stands outside of (M6 W3a).
    solids: Vec<Solid>,
    /// The closed solids whose bounds reach each bucket, in input order.
    solid_buckets: BTreeMap<(i64, i64), Vec<usize>>,
}

/// A closed, convex collider: its footprint's bounds on the ground plane, its lowest and highest corners' heights
/// and every face of it.
struct Solid {
    low: [f64; 2],
    high: [f64; 2],
    bottom: f64,
    top: f64,
    faces: Vec<[[f64; 3]; 3]>,
}

impl ColliderGround {
    /// The ground of a cooked collider set's `World` solids.
    pub fn from_cooked(colliders: &[u8]) -> Result<Self, ZoneCookError> {
        let set = ColliderSet::from_cooked(colliders)
            .map_err(|error| ZoneCookError::invalid("colliders", format!("they don't read: {error}")))?;
        let world = Group::World.mask();
        let solids: Vec<Vec<Triangle>> = (set.colliders.iter())
            .filter(|collider| collider.memberships & world.bits() != 0)
            .filter(|collider| !matches!(collider.shape, sapphire_colliders::CookedShape::Mesh { .. }))
            .map(|collider| {
                let alone = ColliderSet { colliders: vec![collider.clone()], meshes: Vec::new() };
                nav::colliders_to_triangles(&alone, world)
            })
            .collect();
        Self::with_solids(&nav::colliders_to_triangles(&set, world), &solids)
    }

    /// [`Self::new`], with closed solids water stands outside of, each as its faces.
    pub fn with_solids(triangles: &[Triangle], solids: &[Vec<Triangle>]) -> Result<Self, ZoneCookError> {
        let mut ground = Self::new(triangles)?;
        ground.solids = solids
            .iter()
            .map(|faces| {
                let faces: Vec<[[f64; 3]; 3]> =
                    faces.iter().map(|face| face.map(|corner| corner.map(f64::from))).collect();
                let (low, high) = faces.iter().flatten().fold(
                    ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]),
                    |(low, high), corner| {
                        (
                            [low[0].min(corner[0]), low[1].min(corner[2])],
                            [high[0].max(corner[0]), high[1].max(corner[2])],
                        )
                    },
                );
                let (bottom, top) = faces
                    .iter()
                    .flatten()
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(bottom, top), corner| {
                        (bottom.min(corner[1]), top.max(corner[1]))
                    });
                Solid { low, high, bottom, top, faces }
            })
            .collect();
        for (index, solid) in ground.solids.iter().enumerate() {
            if !solid.faces.is_empty() {
                for bucket in buckets(solid.low, solid.high)? {
                    ground.solid_buckets.entry(bucket).or_default().push(index);
                }
            }
        }
        Ok(ground)
    }

    /// The ground of `triangles`: those that face up, as `colliders_to_triangles` writes a top.
    pub fn new(triangles: &[Triangle]) -> Result<Self, ZoneCookError> {
        let mut ground = Self {
            triangles: Vec::new(),
            buckets: BTreeMap::new(),
            solids: Vec::new(),
            solid_buckets: BTreeMap::new(),
        };
        for triangle in triangles {
            let corners = triangle.map(|corner| corner.map(f64::from));
            if up(&corners) <= 0.0 {
                continue;
            }
            let index = u32::try_from(ground.triangles.len()).map_err(|_| {
                ZoneCookError::invalid("colliders", "they have too many faces to stand plants on")
            })?;
            let (low, high) = corners.iter().fold(([f64::MAX; 2], [f64::MIN; 2]), |(low, high), corner| {
                (
                    [low[0].min(corner[0]), low[1].min(corner[2])],
                    [high[0].max(corner[0]), high[1].max(corner[2])],
                )
            });
            for bucket in buckets(low, high)? {
                ground.buckets.entry(bucket).or_default().push(index);
            }
            ground.triangles.push(corners);
        }
        Ok(ground)
    }
}

/// Twice the area of a triangle's footprint, positive when its corners run anticlockwise from above: the y of
/// `(b − a) × (c − a)`.
fn up([a, b, c]: &[[f64; 3]; 3]) -> f64 {
    (b[2] - a[2]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[2] - a[2])
}

impl ColliderGround {
    /// Each face over `(x, z)`, edges included, in the triangles' order: its height there and its normal, both
    /// `f64` products and sums with no root.
    fn faces_at(&self, x: f32, z: f32) -> impl Iterator<Item = (f64, [f64; 3])> + '_ {
        let (px, pz) = (f64::from(x), f64::from(z));
        let bucket = ((px / BUCKET).floor() as i64, (pz / BUCKET).floor() as i64);
        let faces = self.buckets.get(&bucket).map_or(&[][..], Vec::as_slice);
        faces.iter().filter_map(move |&index| {
            let [a, b, c] = self.triangles[index as usize];
            // Over it, edges included: each edge's side of the point as `up` measures a corner's.
            let side = |from: [f64; 3], to: [f64; 3]| {
                (to[2] - from[2]) * (px - from[0]) - (to[0] - from[0]) * (pz - from[2])
            };
            if side(a, b) < 0.0 || side(b, c) < 0.0 || side(c, a) < 0.0 {
                return None;
            }
            let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
            let normal = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            Some((a[1] - (normal[0] * (px - a[0]) + normal[2] * (pz - a[2])) / normal[1], normal))
        })
    }

    /// Occupied bucket origins and widths in metres. A ground scan need not cross empty
    /// space between disconnected collider patches.
    pub(super) fn occupied(&self) -> impl Iterator<Item = ([f64; 2], f64)> + '_ {
        self.buckets.keys().map(|&(x, z)| ([x as f64 * BUCKET, z as f64 * BUCKET], BUCKET))
    }

    /// The ground its triangles cover, `(x, z)` from and to: none with none.
    pub fn bounds(&self) -> Option<([f64; 2], [f64; 2])> {
        let mut corners = self.triangles.iter().flatten();
        let first = corners.next()?;
        Some(corners.fold(([first[0], first[2]], [first[0], first[2]]), |(low, high), corner| {
            ([low[0].min(corner[0]), low[1].min(corner[2])], [high[0].max(corner[0]), high[1].max(corner[2])])
        }))
    }

    /// Under a water surface at `surface` over `(x, z)` (M6 W3a): the highest face at or below it, if any, and
    /// whether any face stands above it there (land, where none is below). A point of the surface inside a closed
    /// solid, a rock or an island standing on the bed, has no bed and is covered: land. A river's reading reads its
    /// depth here too (M6 H3a), so a change here bumps `WATER_COOKER`, which the `.szone`'s key holds as well.
    pub fn under(&self, x: f32, z: f32, surface: f32) -> (Option<f64>, bool) {
        if self.in_solid(x, z, surface) {
            return (None, true);
        }
        self.under_faces(x, z, surface)
    }

    /// As [`Self::under`] after the caller has already ruled out a solid interior.
    pub(super) fn under_faces(&self, x: f32, z: f32, surface: f32) -> (Option<f64>, bool) {
        let surface = f64::from(surface);
        let (mut bed, mut covered) = (None::<f64>, false);
        for (height, _) in self.faces_at(x, z) {
            if height > surface {
                covered = true;
            } else if bed.is_none_or(|bed| height > bed) {
                bed = Some(height);
            }
        }
        (bed, covered)
    }
}

impl ColliderGround {
    /// The lowest face over `surface` at `(x, z)`, its height in metres, if any is (M6 H8a): a bank's top beside water.
    pub fn over(&self, x: f32, z: f32, surface: f32) -> Option<f64> {
        let surface = f64::from(surface);
        self.faces_at(x, z).map(|(height, _)| height).filter(|&height| height > surface).reduce(f64::min)
    }

    /// Whether the point of a water surface at `surface` over `(x, z)` lies inside a closed solid: land, whatever
    /// lies under it (M6 W3a; the terrain's bed reads it too, M6 W13a).
    pub fn in_solid(&self, x: f32, z: f32, surface: f32) -> bool {
        let (x, z) = (f64::from(x), f64::from(z));
        let bucket = ((x / BUCKET).floor() as i64, (z / BUCKET).floor() as i64);
        self.solid_buckets.get(&bucket).is_some_and(|indices| {
            indices.iter().any(|&index| self.solids[index].holds(x, f64::from(surface), z))
        })
    }
}

/// A river's banks where it looks for an obstacle (M6 H3a): its axis the line through `centre` along the
/// stretch, `across` the unit vector at right angles to it across the ground, and the banks `half` either side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Banks {
    pub centre: [f64; 2],
    pub across: [f64; 2],
    pub half: f64,
}

impl ColliderGround {
    /// How far across the ground `(x, z)` lies from the nearest closed solid standing through a water surface at
    /// `surface` and reaching inside the river's `banks` there (a rock or a pier in a river: its lowest corner at
    /// or under the surface, its highest at or over it, and some of its footprint nearer the axis than the banks
    /// are; never a bank or a wall beside it), if one is within `reach` metres: 0 over one's footprint (M6 H3a).
    /// Meshes have no underside, so they're no obstacle. Sums, products, quotients and one square root, each
    /// correctly rounded. A change here bumps `zone::river::RIVER_READING`.
    pub fn obstacle(&self, x: f32, z: f32, surface: f32, reach: f64, banks: &Banks) -> Option<f64> {
        let (x, z, surface) = (f64::from(x), f64::from(z), f64::from(surface));
        let mut nearest: Option<f64> = None;
        for solid in &self.solids {
            if !(solid.bottom <= surface && surface <= solid.top) {
                continue;
            }
            // Its footprint lies within its bounds, so one past `reach` of them is past it.
            let outside = |value: f64, low: f64, high: f64| (low - value).max(value - high).max(0.0);
            let (dx, dz) = (outside(x, solid.low[0], solid.high[0]), outside(z, solid.low[1], solid.high[1]));
            if dx * dx + dz * dz > reach * reach || !solid.reaches_between(banks) {
                continue;
            }
            let squared = solid.footprint_distance_squared(x, z);
            if squared <= reach * reach && nearest.is_none_or(|nearest| squared < nearest) {
                nearest = Some(squared);
            }
        }
        nearest.map(f64::sqrt)
    }
}

#[cfg(test)]
thread_local! {
    pub(super) static SOLID_TESTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Solid {
    /// Whether some of its footprint lies strictly between `banks`: since its footprint is convex, whether its
    /// corners' distances across the axis, the least and the most, overlap the banks' either side.
    fn reaches_between(&self, banks: &Banks) -> bool {
        let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
        for corner in self.faces.iter().flatten() {
            let across = (corner[0] - banks.centre[0]) * banks.across[0]
                + (corner[2] - banks.centre[1]) * banks.across[1];
            (low, high) = (low.min(across), high.max(across));
        }
        low < banks.half && high > -banks.half
    }

    /// The squared distance across the ground from `(x, z)` to its footprint: 0 over one of its faces, and
    /// otherwise to the nearest of its faces' edges, since its footprint is convex and every edge lies on or in
    /// it.
    fn footprint_distance_squared(&self, x: f64, z: f64) -> f64 {
        let mut nearest = f64::INFINITY;
        for &[a, b, c] in &self.faces {
            let side = |from: [f64; 3], to: [f64; 3]| {
                (to[2] - from[2]) * (x - from[0]) - (to[0] - from[0]) * (z - from[2])
            };
            let sides = [side(a, b), side(b, c), side(c, a)];
            let area = (b[2] - a[2]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[2] - a[2]);
            let over = sides.iter().all(|&s| s >= 0.0) || sides.iter().all(|&s| s <= 0.0);
            if area != 0.0 && over {
                return 0.0;
            }
            for (from, to) in [(a, b), (b, c), (c, a)] {
                let (ex, ez) = (to[0] - from[0], to[2] - from[2]);
                let length = ex * ex + ez * ez;
                let t = if length == 0.0 {
                    0.0
                } else {
                    (((x - from[0]) * ex + (z - from[2]) * ez) / length).clamp(0.0, 1.0)
                };
                let (px, pz) = (from[0] + ex * t - x, from[2] + ez * t - z);
                nearest = nearest.min(px * px + pz * pz);
            }
        }
        nearest
    }

    /// Whether `(x, y, z)` lies in it, its faces included: between the lowest and the highest of its faces over
    /// `(x, z)`, as a vertical line meets a convex solid. Sums, products and quotients, as `faces_at`'s.
    fn holds(&self, x: f64, y: f64, z: f64) -> bool {
        #[cfg(test)]
        SOLID_TESTS.set(SOLID_TESTS.get() + 1);
        if !(self.low[0] <= x && x <= self.high[0] && self.low[1] <= z && z <= self.high[1]) {
            return false;
        }
        let mut span = (f64::INFINITY, f64::NEG_INFINITY);
        for &[a, b, c] in &self.faces {
            let side = |from: [f64; 3], to: [f64; 3]| {
                (to[2] - from[2]) * (x - from[0]) - (to[0] - from[0]) * (z - from[2])
            };
            let sides = [side(a, b), side(b, c), side(c, a)];
            let over = sides.iter().all(|&s| s >= 0.0) || sides.iter().all(|&s| s <= 0.0);
            let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
            let normal = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            // A wall is met only at its edges, which the faces beside it already answer for.
            if !over || normal[1] == 0.0 {
                continue;
            }
            let height = a[1] - (normal[0] * (x - a[0]) + normal[2] * (z - a[2])) / normal[1];
            span = (span.0.min(height), span.1.max(height));
        }
        span.0 <= y && y <= span.1
    }
}

impl Ground for ColliderGround {
    fn at(&self, x: f32, z: f32) -> Option<GroundPoint> {
        let mut best: Option<(f64, [f64; 3])> = None;
        for (height, normal) in self.faces_at(x, z) {
            // The highest, and of two as high the first, so the answer is the triangles' order's.
            if best.is_none_or(|(highest, _)| height > highest) {
                best = Some((height, normal));
            }
        }
        best.map(|(height, normal)| GroundPoint { height: height as f32, normal: normal.map(|n| n as f32) })
    }
}

/// A zone's ground with terrain (M6 G2b): the higher of its colliders' face up under a point and its terrain's
/// height field there, so a plant stands on a bridge over the terrain and on the terrain round a rock buried in it.
pub struct TerrainGround<'a> {
    pub colliders: &'a ColliderGround,
    pub field: &'a CookedTerrainField,
}

impl Ground for TerrainGround<'_> {
    fn height(&self, x: f32, z: f32) -> Option<f32> {
        match (self.colliders.height(x, z), self.field.height_at(x, z)) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        }
    }

    fn at(&self, x: f32, z: f32) -> Option<GroundPoint> {
        let terrain = self.field.at(x, z);
        match (self.colliders.at(x, z), terrain) {
            (Some(collider), Some(terrain)) if terrain.height > collider.height => Some(terrain),
            (Some(collider), _) => Some(collider),
            (None, terrain) => terrain,
        }
    }
}

/// The ground a zone's sets share, kept from one set's cook to the next while the colliders are the same.
#[derive(Default)]
pub struct SharedGround(Mutex<Option<(blake3::Hash, Arc<ColliderGround>)>>);

impl SharedGround {
    /// The ground of `colliders`, made by the first set that asks.
    pub fn of(&self, colliders: &[u8]) -> Result<Arc<ColliderGround>, ZoneCookError> {
        let hash = blake3::hash(colliders);
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((kept_hash, ground)) = &*kept
            && *kept_hash == hash
        {
            return Ok(Arc::clone(ground));
        }
        let ground = Arc::new(ColliderGround::from_cooked(colliders)?);
        *kept = Some((hash, Arc::clone(&ground)));
        Ok(ground)
    }
}

/// Cooks the cell `cell`'s set of `foliage`, on `grid`, standing on `ground`, kept off what of the zone `around`
/// its rules say and less what the cell's tile of `strokes` took out (M6 G7): the `.sscatter`'s bytes, read back
/// through the runtime's check. With the zone's terrain's `sink`, each tree of a kind with an impostor takes its
/// card's sink (M6 W16d, `sapphire_zone::foliage::sink`); every other plant's byte is 0. Beside the bytes, a note
/// of the trees whose ground errs past what a sink byte holds, if any do.
pub fn cook(
    foliage: &FoliageDocument,
    ground: &impl Ground,
    sink: Option<&TerrainSink<'_>>,
    around: &Surroundings,
    grid: Grid,
    cell: CellCoord,
    strokes: Option<&StrokeTile<'_>>,
) -> Result<(Vec<u8>, Option<String>), ZoneCookError> {
    let mut set = scatter_set(foliage, ground, around, grid, cell, strokes)?;
    let mut note = None;
    if let Some(sink) = sink {
        // A tree whose ground errs past what the byte holds sinks its most alone, and may float: said, not hidden.
        let mut past = (0u32, 0.0f32);
        for run in &set.runs {
            if !foliage.kinds[run.kind as usize].impostor {
                continue;
            }
            let chunks = &set.chunks[run.first_chunk as usize..][..run.chunk_count as usize];
            for chunk in chunks {
                for instance in &mut set.instances[chunk.first as usize..][..chunk.count as usize] {
                    let (byte, most) = sink.bound(instance.position);
                    if most > sapphire_zone::foliage::sink::MOST {
                        past = (past.0 + 1, past.1.max(most));
                    }
                    *instance = instance.with_sink(byte);
                }
            }
        }
        note = (past.0 > 0).then(|| {
            format!(
                "cell ({}, {}): {} trees' ground errs up to {:.1} m under their roots, past the {} m an impostor's \
                 sink holds, so their cards may float",
                cell.x,
                cell.z,
                past.0,
                past.1,
                sapphire_zone::foliage::sink::MOST
            )
        });
    }
    let cooked = set.to_cooked()?;
    sapphire_zone::ScatterSet::read(&cooked)?;
    Ok((cooked.into_vec(), note))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ramp rising 1 m in 10 along X over a 20 m square, and a box's top 2 m up over part of it.
    fn ground() -> ColliderGround {
        let ramp: [Triangle; 2] = [
            [[0.0, 0.0, 0.0], [0.0, 0.0, 20.0], [20.0, 2.0, 20.0]],
            [[0.0, 0.0, 0.0], [20.0, 2.0, 20.0], [20.0, 2.0, 0.0]],
        ];
        let roof: [Triangle; 2] = [
            [[4.0, 3.0, 4.0], [4.0, 3.0, 8.0], [8.0, 3.0, 8.0]],
            [[4.0, 3.0, 4.0], [8.0, 3.0, 8.0], [8.0, 3.0, 4.0]],
        ];
        // The roof's underside, which faces down, is never ground.
        let under: Triangle = [[4.0, 2.5, 4.0], [8.0, 2.5, 8.0], [4.0, 2.5, 8.0]];
        let triangles: Vec<Triangle> = ramp.into_iter().chain(roof).chain([under]).collect();
        ColliderGround::new(&triangles).expect("small")
    }

    #[test]
    fn the_ground_is_the_highest_face_up_under_a_point() {
        let ground = ground();
        let on_ramp = ground.at(15.0, 10.0).expect("over the ramp");
        assert!((on_ramp.height - 1.5).abs() < 1e-6, "{on_ramp:?}");
        let [nx, ny, nz] = on_ramp.normal;
        assert!(ny > 0.0 && nx < 0.0 && nz.abs() < 1e-6, "it leans back up the ramp: {on_ramp:?}");
        assert_eq!(ground.at(6.0, 6.0).expect("over the roof").height, 3.0);
        assert_eq!(ground.at(4.0, 6.0).expect("on the roof's edge").height, 3.0);
        assert_eq!(ground.at(-1.0, 5.0), None, "off every face");
        assert_eq!(ground.at(5.0, 300.0), None, "in no bucket");
    }

    /// One 20 m cell of terrain rising along +Z, about 4 m over the cell, with a hole in its −X, −Z square.
    fn terrain() -> CookedTerrainField {
        let side: u32 = 21;
        let heights = (0..side * side).map(|index| (index / side) as u16 * 3_000).collect();
        let mut holes = vec![0; ((side - 1) * (side - 1)).div_ceil(32) as usize];
        holes[0] = 1;
        let cell = sapphire_zone::terrain::CookedFieldCell { coord: [0, 0], heights, holes };
        CookedTerrainField { spacing: 1.0, side, height_min: 0.0, height_max: 4.0, cells: vec![cell] }
    }

    /// On terrain a plant stands on the higher of the colliders and the field, the field's height read by
    /// `height_at` exactly; a hole with no collider over it grows nothing.
    #[test]
    fn a_plant_stands_on_the_higher_of_the_colliders_and_the_terrain() {
        let (colliders, field) = (ground(), terrain());
        let ground = TerrainGround { colliders: &colliders, field: &field };
        let low = ground.at(15.0, 2.0).expect("over the ramp");
        assert!((low.height - 1.5).abs() < 1e-6, "the ramp is over the terrain here: {low:?}");
        let high = ground.at(15.0, 15.0).expect("on the terrain");
        assert_eq!(Some(high.height), field.height_at(15.0, 15.0), "the terrain is over the ramp here");
        assert!(high.height > 2.5, "{high:?}");
        let [nx, ny, nz] = high.normal;
        assert!(ny > 0.0 && nx.abs() < 1e-6 && nz < 0.0, "it leans back down the slope: {high:?}");
        assert_eq!(ground.at(6.0, 6.0).expect("on the roof").height, 3.0);
        let bare = ColliderGround::new(&[]).expect("empty");
        let bare = TerrainGround { colliders: &bare, field: &field };
        for (x, z) in [(3.25, 7.5), (19.5, 0.5), (0.0, 20.0)] {
            assert_eq!(bare.at(x, z).map(|point| point.height), field.height_at(x, z), "at ({x}, {z})");
        }
        assert_eq!(bare.at(0.5, 0.5), None, "in the hole");
        assert_eq!(bare.at(25.0, 5.0), None, "off the field");
    }

    /// M6 W16d: on rolling terrain each tree of a kind with an impostor (the grove's oaks) takes its sink byte,
    /// some of them one that sinks, and every other plant 0; the same bytes twice.
    #[test]
    fn an_impostor_trees_instance_carries_its_sink_and_no_other_plants_does() {
        use sapphire_zone::foliage::sink::TerrainSink;
        use sapphire_zone::terrain::CookedFieldCell;
        let to_aligned = |bytes: &[u8]| {
            let mut aligned: sapphire_serialize::cooked::AlignedVec =
                sapphire_serialize::cooked::AlignedVec::new();
            aligned.extend_from_slice(bytes);
            aligned
        };
        let grove = FoliageDocument::from_ron(include_str!(
            "../../../../crates/sapphire_zone/testdata/grove.foliage.ron"
        ))
        .expect("reads");
        // Four 32 m cells about the grove's middle, rolling 1.5 m either way about 1 m, where its ferns grow.
        let side = 33u32;
        let cells = [[-1, -1], [-1, 0], [0, -1], [0, 0]]
            .into_iter()
            .map(|coord: [i32; 2]| {
                let heights = (0..side * side)
                    .map(|index| {
                        let x = (coord[0] * 32 + (index % side) as i32) as f32;
                        let z = (coord[1] * 32 + (index / side) as i32) as f32;
                        let metres = 1.0 + 1.5 * (x / 7.0).sin() * (z / 9.0).cos();
                        ((metres + 10.0) / 20.0 * 65535.0).round() as u16
                    })
                    .collect();
                CookedFieldCell {
                    coord,
                    heights,
                    holes: vec![0; ((side - 1) * (side - 1)).div_ceil(32) as usize],
                }
            })
            .collect();
        let field = CookedTerrainField { spacing: 1.0, side, height_min: -10.0, height_max: 10.0, cells };
        let bare = ColliderGround::new(&[]).expect("empty");
        let ground = TerrainGround { colliders: &bare, field: &field };
        let sink = TerrainSink::new(&field).expect("cells");
        let grid = Grid { cell_size: 32.0 };
        let around = Surroundings::default();
        let (mut oaks, mut others, mut sunk) = (0, 0, 0);
        for cell in [CellCoord { x: 0, z: -1 }, CellCoord { x: -1, z: -1 }] {
            let (cooked, note) =
                cook(&grove, &ground, Some(&sink), &around, grid, cell, None).expect("cooks");
            assert_eq!(note, None, "no tree's ground errs past 16 m");
            assert_eq!(
                cooked,
                cook(&grove, &ground, Some(&sink), &around, grid, cell, None).expect("cooks").0
            );
            let aligned = to_aligned(&cooked);
            let set = sapphire_zone::ScatterSet::read(&aligned).expect("reads");
            for placed in set.plants() {
                let instance = placed.instance;
                let expected = if placed.kind == 0 { sink.byte(instance.position) } else { 0 };
                assert_eq!(instance.sink(), expected, "kind {} at {:?}", placed.kind, instance.position);
                oaks += usize::from(placed.kind == 0);
                others += usize::from(placed.kind != 0);
                sunk += usize::from(instance.sink() != 0);
            }
            // Without the terrain's sink, as on a zone without terrain, no plant's byte is set.
            let (flat, _) = cook(&grove, &ground, None, &around, grid, cell, None).expect("cooks");
            let aligned = to_aligned(&flat);
            let flat = sapphire_zone::ScatterSet::read(&aligned).expect("reads");
            assert!(flat.plants().all(|placed| placed.instance.sink() == 0));
        }
        assert!(oaks > 4 && others > 4 && sunk > 0, "{sunk} of {oaks} oaks sink, {others} other plants");
    }

    #[test]
    fn a_face_too_wide_to_bucket_is_refused() {
        for span in [1e5, 6e19, 1e25] {
            let huge: Triangle = [[-span, 0.0, -span], [-span, 0.0, span], [span, 0.0, span]];
            let error = ColliderGround::new(&[huge]).err().expect("refused").to_string();
            assert!(error.contains("colliders"), "{error}");
        }
    }

    #[test]
    fn the_shared_ground_is_made_once_for_the_same_colliders() {
        use sapphire_colliders::{ColliderDocument, ColliderEntry, ColliderShape, Rotation};
        let entry = ColliderEntry {
            name: "floor".to_owned(),
            shape: ColliderShape::Box { half_extents: [10.0, 0.5, 10.0] },
            position: [0.0, -0.5, 0.0],
            rotation: Rotation::default(),
            groups: vec![Group::World],
        };
        let set = ColliderDocument { colliders: vec![entry] }.cook().expect("cooks");
        let bytes = set.to_cooked().expect("writes");
        let shared = SharedGround::default();
        let first = shared.of(&bytes).expect("reads");
        assert!(Arc::ptr_eq(&first, &shared.of(&bytes).expect("reads")));
        assert_eq!(first.at(1.0, 2.0).expect("on the floor").height, 0.0);
    }
}
