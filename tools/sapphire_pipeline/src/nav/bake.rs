//! One tile through `rerecast`, and a whole set of triangles through tiles and the stitch.

use std::collections::BTreeMap;

use glam::{UVec3, Vec3, Vec3A};
use rerecast::{
    Aabb3d, AreaType, BuildContoursFlags, HeightfieldBuilder, PolygonNavmesh, RegionId, RegionVertexId,
    TriMesh,
};
use sapphire_navmesh::NavMesh;
use sapphire_serialize::postcard;
use serde::{Deserialize, Serialize};

use super::NavBakeError;
use super::contours::{any_crossed, follow_cells, merge_holes};
use super::geometry::{Triangle, is_walkable};
use super::limit::{STALL_LIMIT, Stopped, with_limit};
use super::stitch::{SeamReport, stitch};
use crate::cache::{Cache, CacheKey, Stage};

/// One tile's bake, for its entry in the cache. Bump the version whenever a tile's bake changes for the
/// same triangles and settings. `rerecast`'s version is in here by being pinned (`nav_bake`'s test).
pub const TILE_BAKER: Stage = Stage { name: "nav tile", version: 4 };

/// How many threads a bake's tiles take at most, as a cook's own assets do.
const WORKERS: usize = 4;

/// What a bake is for: the character it's for, and how fine it looks.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct BakeSettings {
    /// A cell's side on the XZ plane, in metres. A power of two, so tiles' corners are exact.
    pub cell_size: f32,
    /// A cell's height, in metres. A power of two for the same reason.
    pub cell_height: f32,
    /// A tile's side, in cells.
    pub tile_cells: i32,
    pub agent_radius: f32,
    pub agent_height: f32,
    /// The highest step a character climbs, in metres.
    pub climb: f32,
    /// The cosine of the steepest walkable slope.
    pub slope_cos: f32,
}

impl BakeSettings {
    /// The controller's default character: a capsule 0.3 m by 1.6 m, stepping 0.3 m, on slopes to 50°
    /// (`ControllerProfile`), in 16 m tiles.
    pub const CHARACTER: Self = Self {
        cell_size: 0.125,
        cell_height: 0.03125,
        tile_cells: 128,
        agent_radius: 0.3,
        agent_height: 1.6,
        climb: 0.3,
        // cos 50°, written out: `std`'s `cos` isn't pinned.
        slope_cos: 0.642_787_6,
    };

    fn tile_size(&self) -> f32 {
        self.tile_cells as f32 * self.cell_size
    }

    fn walkable_radius(&self) -> u16 {
        (self.agent_radius / self.cell_size).ceil() as u16
    }

    fn walkable_height(&self) -> u16 {
        (self.agent_height / self.cell_height).ceil() as u16
    }

    /// In whole cells of height.
    pub(super) fn walkable_climb(&self) -> u16 {
        (self.climb / self.cell_height).floor() as u16
    }

    /// How far past a tile's edge it reads, in cells: enough for erosion to see what's beyond, as
    /// Recast's own tile samples do.
    fn border(&self) -> u16 {
        self.walkable_radius().saturating_add(3)
    }

    /// Check absolute cell coordinates before binning triangles or expanding a tile's border.
    pub(super) fn check_bounds(&self, (low, high): TileBounds) -> Result<(), NavBakeError> {
        if self.tile_cells > MAX_TILE_CELLS {
            return Err(NavBakeError::TileTooLarge { cells: self.tile_cells, limit: MAX_TILE_CELLS });
        }
        if self.tile_cells <= 0
            || !self.tile_size().is_finite()
            || self.cell_size <= 0.0
            || !self.cell_height.is_finite()
            || self.cell_height <= 0.0
            || !self.agent_radius.is_finite()
            || self.agent_radius < 0.0
            || self.walkable_radius() > u16::MAX / MAX_EDGE_CELLS_PER_RADIUS
            || low[0] > high[0]
            || low[1] > high[1]
        {
            return Err(NavBakeError::InvalidBounds);
        }
        let side = |axis: usize| u64::from(high[axis].abs_diff(low[axis])) + 1;
        let tiles = side(0).saturating_mul(side(1));
        if tiles > super::MAX_TILES {
            return Err(NavBakeError::TooManyTiles { tiles, limit: super::MAX_TILES });
        }
        let cells = i64::from(self.tile_cells);
        let reach = i64::from(self.border());
        for coord in [low, high] {
            for axis in coord {
                let start = i64::from(axis) * cells;
                for corner in [start - reach, start + cells + reach] {
                    if i32::try_from(corner).is_err() || !(corner as f32 * self.cell_size).is_finite() {
                        return Err(NavBakeError::OutOfCells { coord });
                    }
                }
            }
        }
        Ok(())
    }
}

/// The rows of cells every tile of every bake has, in metres: a vertex's height is counted from the first.
/// Fixed, rather than taken from what's being baked, so a tile's bake is a function of what reaches
/// that tile alone: a tower going up in one corner of a zone leaves every other tile's cells where they
/// were. Rows cost nothing until a span stands in one, as `rerecast` keeps columns of spans.
pub const ROWS: (f32, f32) = (-1000.0, 1000.0);
/// How many cells of height a tile can hold: `rerecast` keeps a span's floor and ceiling in 16 bits.
const MAX_ROWS: f32 = u16::MAX as f32;
/// `rerecast`'s defaults for what's left: 1 m² of voxels to keep a region and 6 m² to merge one at
/// these cells' sizes, and contour simplification in its recommended range.
const MIN_REGION_AREA: u16 = 64;
const MERGE_REGION_AREA: u16 = 400;
const MAX_SIMPLIFICATION_ERROR: f32 = 1.3;
/// The longest side a tile can have: `rerecast` 0.5 keeps a squared diagonal in 16 bits when it
/// triangulates, which wraps past about 181 cells on a side.
pub const MAX_TILE_CELLS: i32 = 180;
const MAX_EDGE_CELLS_PER_RADIUS: u16 = 8;
/// The area ground kept off rasterizes as ([`Ground::kept_off`]): walkable to `rerecast`'s filters, so it stands
/// as ground through them, and unwalkable from the compact field on, before the walkable area's erosion. Below
/// [`AreaType::DEFAULT_WALKABLE`], so a column walkable ground shares with it merges walkable.
const KEPT_OFF: AreaType = AreaType(1);
/// The area rolling ground bakes as ([`Ground::rolling`]): an area of its own, so its regions, and so its
/// polygons, never take in a collider's floor, and each polygon it gives is the ground's ([`TilePolygon::ground`]).
const ROLLING: AreaType = AreaType(2);
const MAX_CORNERS_PER_POLYGON: u16 = 6;

/// One tile's polygons, in whole cells from the bake's origin.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tile {
    pub coord: [i32; 2],
    pub polygons: Vec<TilePolygon>,
    /// Whether its contours follow the cells, since simplifying them left one crossing itself.
    pub cell_exact: bool,
    /// Holes nothing could join, whose insides count as walkable.
    pub holes_lost: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TilePolygon {
    pub corners: Vec<[i32; 3]>,
    /// Beside `corners`: what's across the edge from this corner to the next.
    pub across: Vec<Across>,
    /// Whether it's rolling ground's ([`Ground::rolling`]): its height is the terrain's, not its corners' plane
    /// (`sapphire_navmesh`'s `NavMesh::ground`).
    pub ground: bool,
}

impl TilePolygon {
    /// Whether no three corners in a row turn backward, as `sapphire_navmesh` will insist.
    fn winds_right(&self) -> bool {
        let n = self.corners.len();
        (0..n).all(|i| {
            let (a, b, c) = (self.corners[i], self.corners[(i + 1) % n], self.corners[(i + 2) % n]);
            i64::from(b[2] - a[2]) * i64::from(c[0] - a[0]) - i64::from(b[0] - a[0]) * i64::from(c[2] - a[2])
                >= 0
        })
    }
}

/// What a tile's polygon edge meets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Across {
    Wall,
    /// A polygon of the same tile.
    Polygon(u32),
    /// The tile's edge on this side: what's there is the next tile's to say.
    Seam(Seam),
}

/// A tile's sides, as `rerecast` numbers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Seam {
    LowX = 0,
    HighZ = 1,
    HighX = 2,
    LowZ = 3,
}

/// Which tiles a triangle's footprint reaches, borders included, as inclusive coordinates.
pub fn tile_range(triangle: &Triangle, settings: &BakeSettings) -> ([i32; 2], [i32; 2]) {
    let size = settings.tile_size();
    let border = f32::from(settings.border()) * settings.cell_size;
    let span = |axis: usize| {
        let low = triangle.iter().map(|c| c[axis]).fold(f32::MAX, f32::min);
        let high = triangle.iter().map(|c| c[axis]).fold(f32::MIN, f32::max);
        (((low - border) / size).floor() as i32, ((high + border) / size).floor() as i32)
    };
    let (x, z) = (span(0), span(2));
    ([x.0, z.0], [x.1, z.1])
}

/// What a bake reads, as triangles, each list in the order it was made (M6 W12c split it in three).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ground {
    /// Walkable where their slope allows: a zone's colliders.
    pub solids: Vec<Triangle>,
    /// Walkable where their slope allows, and curved: a terrain's squares. A polygon has no heights but its
    /// corners', so over a hill's crown or a valley's floor one wide polygon's plane stands metres off the ground.
    /// Rolling ground bakes as an area of its own, and each polygon it gives is flagged as the ground's, whose
    /// height the runtime reads from the terrain (`sapphire_nav`'s height source), not from its plane. Colliders'
    /// floors and ramps are flat, so a polygon's corners hold their heights, and they bake as they always did.
    pub rolling: Vec<Triangle>,
    /// Solid, never walked: a terrain's no-navigation squares. They rasterize as an area of their own, so they
    /// stand in the voxels as the collision world's ground does, hiding what's under them, leaving no ledge
    /// beside them, and never taken for a curb over ground a climb below (`rerecast`'s low-hanging-obstacle
    /// filter would make an unwalkable span there walkable); then, before erosion, they're unwalkable. No polygon
    /// is made over them, and erosion holds the polygons round them about a character's radius off, as off a
    /// wall: rather than left out, which would open a hole onto whatever lies under them.
    pub kept_off: Vec<Triangle>,
}

impl Ground {
    /// Solids alone, as colliders are.
    pub fn solids(triangles: &[Triangle]) -> Self {
        Self { solids: triangles.to_vec(), ..Self::default() }
    }

    /// How many triangles, in all three lists.
    pub fn len(&self) -> usize {
        self.solids.len() + self.rolling.len() + self.kept_off.len()
    }

    /// Whether it has none.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Every triangle with its area, as `rerecast` rasterizes it, in the lists' order.
    fn marked(&self, slope_cos: f32) -> impl Iterator<Item = (&Triangle, AreaType)> + '_ {
        let walkable = move |triangle: &Triangle, area: AreaType| {
            if is_walkable(triangle, slope_cos) { area } else { AreaType::NOT_WALKABLE }
        };
        (self.solids.iter().map(move |triangle| (triangle, walkable(triangle, AreaType::DEFAULT_WALKABLE))))
            .chain(self.rolling.iter().map(move |triangle| (triangle, walkable(triangle, ROLLING))))
            .chain(self.kept_off.iter().map(move |triangle| (triangle, walkable(triangle, KEPT_OFF))))
    }
}

/// Bakes one tile from the ground that reaches it. `None` if nothing in it can be walked on.
pub fn bake_tile(
    ground: &Ground,
    coord: [i32; 2],
    settings: &BakeSettings,
) -> Result<Option<Tile>, NavBakeError> {
    settings.check_bounds((coord, coord))?;
    if (ROWS.1 - ROWS.0) / settings.cell_height > MAX_ROWS {
        return Err(NavBakeError::RowsTooFine { cell_height: settings.cell_height });
    }
    let failed = |stage: &'static str| {
        move |error: &dyn std::fmt::Display| NavBakeError::Rerecast { stage, message: error.to_string() }
    };

    let mut trimesh = TriMesh::default();
    let mut any_walkable = false;
    for (index, (triangle, area)) in ground.marked(settings.slope_cos).enumerate() {
        let first = index as u32 * 3;
        trimesh.vertices.extend(triangle.iter().map(|&corner| Vec3A::from_array(corner)));
        trimesh.indices.push(UVec3::new(first, first + 1, first + 2));
        any_walkable |= area == AreaType::DEFAULT_WALKABLE || area == ROLLING;
        trimesh.area_types.push(area);
    }
    if !any_walkable {
        return Ok(None);
    }

    let border = settings.border();
    let cell = settings.cell_size;
    let corner = |tile: i32, border: i32| (tile * settings.tile_cells + border) as f32 * cell;
    let reach = i32::from(border);
    let aabb = Aabb3d {
        min: Vec3::new(corner(coord[0], -reach), ROWS.0, corner(coord[1], -reach)),
        max: Vec3::new(corner(coord[0] + 1, reach), ROWS.1, corner(coord[1] + 1, reach)),
    };

    let (height, climb, radius) =
        (settings.walkable_height(), settings.walkable_climb(), settings.walkable_radius());
    let mut heightfield = HeightfieldBuilder { aabb, cell_size: cell, cell_height: settings.cell_height }
        .build()
        .map_err(|error| failed("heightfield")(&error))?;
    heightfield.rasterize_triangles(&trimesh, climb).map_err(|error| failed("rasterizer")(&error))?;
    heightfield.filter_low_hanging_walkable_obstacles(climb);
    heightfield.filter_ledge_spans(height, climb);
    heightfield.filter_walkable_low_height_spans(height);

    let mut compact =
        heightfield.into_compact(height, climb).map_err(|error| failed("compact heightfield")(&error))?;
    for area in compact.areas.iter_mut() {
        if *area == KEPT_OFF {
            *area = AreaType::NOT_WALKABLE;
        }
    }
    compact.erode_walkable_area(radius);
    compact.build_distance_field();
    compact
        .build_regions(border, MIN_REGION_AREA, MERGE_REGION_AREA)
        .map_err(|error| failed("regions")(&error))?;
    let max_edge = radius * MAX_EDGE_CELLS_PER_RADIUS;
    let mut with_holes_lost = None;
    let mut last_error = None;
    // Simplified first. `rerecast` keeps an edge between two regions straight whatever the limit, so
    // one that bends can cross its own contour, and only following the cells gets it back.
    for cell_exact in [false, true] {
        let mut contours =
            compact.build_contours(MAX_SIMPLIFICATION_ERROR, max_edge, BuildContoursFlags::DEFAULT);
        if cell_exact {
            follow_cells(&mut contours);
        }
        if any_crossed(&contours) {
            continue;
        }
        let (_, holes_lost) = merge_holes(&mut contours);
        // Keeps `rerecast` 0.5 out of its vertex removal for these, which can hang (upstream's open #62).
        // A stitch cuts edges where its neighbour has corners, so the extra corners cost nothing there.
        for contour in &mut contours.contours {
            for (_, flags) in &mut contour.vertices {
                *flags &= !RegionVertexId::BORDER_VERTEX.bits();
            }
        }
        match contours.into_polygon_mesh(MAX_CORNERS_PER_POLYGON) {
            Err(error) => last_error = Some(failed("polygon mesh")(&error)),
            Ok(mesh) => {
                if mesh.polygon_count() == 0 {
                    return Ok(None);
                }
                let tile = tile_from(&mesh, coord, cell_exact, holes_lost as u32, settings);
                if !tile.polygons.iter().all(TilePolygon::winds_right) {
                    continue;
                }
                if holes_lost == 0 {
                    return Ok(Some(tile));
                }
                with_holes_lost.get_or_insert(tile);
            }
        }
    }
    match (with_holes_lost, last_error) {
        (Some(tile), _) => Ok(Some(tile)),
        (None, Some(error)) => Err(error),
        (None, None) => Err(NavBakeError::Tangled { coord }),
    }
}

/// `rerecast`'s tile in whole cells from the bake's origin, with its sides named.
fn tile_from(
    mesh: &PolygonNavmesh,
    coord: [i32; 2],
    cell_exact: bool,
    holes_lost: u32,
    settings: &BakeSettings,
) -> Tile {
    let nvp = mesh.max_vertices_per_polygon as usize;
    let border = RegionId::BORDER_REGION.bits();
    let mut polygons = Vec::with_capacity(mesh.polygon_count());
    for polygon in 0..mesh.polygon_count() {
        let vertices = &mesh.polygons[polygon * nvp..(polygon + 1) * nvp];
        let neighbours = &mesh.polygon_neighbors[polygon * nvp..(polygon + 1) * nvp];
        let count = vertices.iter().take_while(|&&v| v != PolygonNavmesh::NO_INDEX).count();
        let corners = vertices[..count]
            .iter()
            .map(|&v| {
                let at = mesh.vertices[v as usize];
                [
                    coord[0] * settings.tile_cells + i32::from(at.x),
                    i32::from(at.y),
                    coord[1] * settings.tile_cells + i32::from(at.z),
                ]
            })
            .collect();
        let across = neighbours[..count]
            .iter()
            .map(|&neighbour| {
                if neighbour == PolygonNavmesh::NO_CONNECTION {
                    Across::Wall
                } else if neighbour & border != 0 {
                    Across::Seam(match neighbour & 3 {
                        0 => Seam::LowX,
                        1 => Seam::HighZ,
                        2 => Seam::HighX,
                        _ => Seam::LowZ,
                    })
                } else {
                    Across::Polygon(u32::from(neighbour))
                }
            })
            .collect();
        polygons.push(TilePolygon { corners, across, ground: mesh.areas[polygon] == ROLLING });
    }
    Tile { coord, polygons, cell_exact, holes_lost }
}

/// A finished bake.
#[derive(Clone, Debug)]
pub struct Baked {
    pub mesh: NavMesh,
    pub seams: SeamReport,
    pub stats: BakeStats,
}

/// What a bake read and made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BakeStats {
    /// Every triangle read, of all three kinds of [`Ground`].
    pub triangles: usize,
    /// Tiles something reached, and tiles that came out with polygons.
    pub tiles_read: usize,
    pub tiles_kept: usize,
    /// Tiles the cache had, whose triangles and settings hadn't changed since they baked.
    pub tiles_cached: usize,
    /// Tiles whose contours had to follow the cells, and holes lost in spite of that.
    pub tiles_cell_exact: usize,
    pub holes_lost: usize,
}

/// Which tiles to bake, as inclusive coordinates: a zone says where a character can be, since the
/// ground drawn past that can go on for kilometres.
pub type TileBounds = ([i32; 2], [i32; 2]);

/// What a tile's bake is keyed by: its place, what it's for and every bit of what reaches it. Rolling ground and
/// ground kept off add to the hash only where a tile has some, so a tile of solids alone keys as it did before
/// there were any.
fn tile_key(coord: [i32; 2], ground: &Ground, settings: &BakeSettings) -> CacheKey {
    let mut hash = blake3::Hasher::new();
    hash.update(&coord[0].to_le_bytes());
    hash.update(&coord[1].to_le_bytes());
    hash.update(&postcard::to_allocvec(settings).expect("settings always encode"));
    for value in ground.solids.iter().flatten().flatten() {
        hash.update(&value.to_bits().to_le_bytes());
    }
    for (tag, triangles) in [(&b"rolling"[..], &ground.rolling), (&b"kept off"[..], &ground.kept_off)] {
        if !triangles.is_empty() {
            hash.update(tag);
            hash.update(&(triangles.len() as u64).to_le_bytes());
            for value in triangles.iter().flatten().flatten() {
                hash.update(&value.to_bits().to_le_bytes());
            }
        }
    }
    CacheKey::tile(&hash.finalize(), TILE_BAKER)
}

/// Bakes solids into one graph, a tile at a time, within `bounds`, baking every tile.
pub fn bake(
    triangles: &[Triangle],
    bounds: TileBounds,
    settings: &BakeSettings,
) -> Result<Baked, NavBakeError> {
    bake_cached(&Ground::solids(triangles), bounds, settings, None)
}

/// A tile for the workers: the ground that reaches it.
struct TileJob {
    coord: [i32; 2],
    ground: Ground,
}

/// [`bake`] of any [`Ground`], taking from `cache` every tile whose triangles it has seen, and filling it with the
/// rest. The stitch always runs, and takes a millisecond or so.
pub fn bake_cached(
    ground: &Ground,
    bounds: TileBounds,
    settings: &BakeSettings,
    cache: Option<&Cache>,
) -> Result<Baked, NavBakeError> {
    settings.check_bounds(bounds)?;
    // By (z, x), and each tile's triangles in the input's order, so nothing depends on a hash.
    let mut by_tile: BTreeMap<(i32, i32), Ground> = BTreeMap::new();
    type List = fn(&mut Ground) -> &mut Vec<Triangle>;
    let lists: [(&[Triangle], List); 3] = [
        (&ground.solids, |ground| &mut ground.solids),
        (&ground.rolling, |ground| &mut ground.rolling),
        (&ground.kept_off, |ground| &mut ground.kept_off),
    ];
    for (triangles, list) in lists {
        for triangle in triangles {
            let (low, high) = tile_range(triangle, settings);
            for z in low[1].max(bounds.0[1])..=high[1].min(bounds.1[1]) {
                for x in low[0].max(bounds.0[0])..=high[0].min(bounds.1[0]) {
                    list(by_tile.entry((z, x)).or_default()).push(*triangle);
                }
            }
        }
    }
    if by_tile.is_empty() {
        return Err(NavBakeError::Nothing);
    }
    let tiles_read = by_tile.len();
    let mut found: BTreeMap<(i32, i32), Option<Tile>> = BTreeMap::new();
    let mut jobs = Vec::new();
    for ((z, x), tile) in by_tile {
        let corners = tile.solids.iter().chain(&tile.rolling).chain(&tile.kept_off).flatten();
        if let Some(&y) = corners.map(|corner| &corner[1]).find(|y| !(ROWS.0..=ROWS.1).contains(*y)) {
            return Err(NavBakeError::OutOfRows { y, low: ROWS.0, high: ROWS.1 });
        }
        if let Some(cache) = cache
            && let Some(bytes) = cache.get(&tile_key([x, z], &tile, settings))?
            && let Ok(tile) = postcard::from_bytes(&bytes)
        {
            found.insert((z, x), tile);
            continue;
        }
        jobs.push(TileJob { coord: [x, z], ground: tile });
    }
    let tiles_cached = found.len();
    let keys: Option<Vec<CacheKey>> =
        cache.map(|_| jobs.iter().map(|job| tile_key(job.coord, &job.ground, settings)).collect());
    let coords: Vec<[i32; 2]> = jobs.iter().map(|job| job.coord).collect();
    let workers = std::thread::available_parallelism().map_or(1, |count| count.get()).min(WORKERS);
    let on_threads = *settings;
    let baked = with_limit(jobs, workers, STALL_LIMIT, move |job: &TileJob| {
        bake_tile(&job.ground, job.coord, &on_threads)
    })
    .map_err(|stopped| match stopped {
        Stopped::Start { message } => NavBakeError::WorkerStart { message },
        Stopped::Stalled { index } => {
            NavBakeError::Stalled { coord: coords[index], seconds: STALL_LIMIT.as_secs() }
        }
        Stopped::Panicked { index, message } => NavBakeError::Panicked { coord: coords[index], message },
    })?;
    // The lowest tile's error, whichever thread came to it first.
    for (index, tile) in baked.into_iter().enumerate() {
        let tile = tile?;
        if let (Some(cache), Some(keys)) = (cache, &keys) {
            cache.put(&keys[index], &postcard::to_allocvec(&tile).expect("a tile always encodes"))?;
        }
        found.insert((coords[index][1], coords[index][0]), tile);
    }
    let tiles: Vec<Tile> = found.into_values().flatten().collect();
    let stats = BakeStats {
        triangles: ground.len(),
        tiles_read,
        tiles_kept: tiles.len(),
        tiles_cached,
        tiles_cell_exact: tiles.iter().filter(|tile| tile.cell_exact).count(),
        holes_lost: tiles.iter().map(|tile| tile.holes_lost as usize).sum(),
    };
    let (mesh, seams) = stitch(&tiles, settings)?;
    Ok(Baked { mesh, seams, stats })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tile_past_what_rerecast_can_triangulate_is_refused() {
        let settings = BakeSettings { tile_cells: MAX_TILE_CELLS + 1, ..BakeSettings::CHARACTER };
        let refused = bake_tile(&Ground::default(), [0, 0], &settings);
        assert!(matches!(refused, Err(NavBakeError::TileTooLarge { .. })), "{refused:?}");
    }

    #[test]
    fn tile_bounds_include_the_border_and_reject_bad_cell_sizes() {
        use crate::nav::tiles_over;
        let settings = BakeSettings::CHARACTER;
        let far = [268_435_456.0, 0.0];
        assert!(matches!(tiles_over(far, far, &settings), Err(NavBakeError::OutOfCells { .. })));
        assert!(matches!(
            bake_tile(&Ground::default(), [16_777_215, 0], &settings),
            Err(NavBakeError::OutOfCells { .. })
        ));
        assert!(tiles_over([1.0; 2], [0.0; 2], &settings).is_err());
        assert!(tiles_over([f32::NAN; 2], [0.0; 2], &settings).is_err());
        for cell_size in [0.0, -1.0, f32::INFINITY, f32::NAN] {
            assert!(tiles_over([0.0; 2], [0.0; 2], &BakeSettings { cell_size, ..settings }).is_err());
        }
        assert_eq!(tiles_over([-1.0, 0.0], [-1.0, 0.0], &settings).unwrap(), ([-1, 0], [-1, 0]));
    }

    #[test]
    fn rows_too_fine_for_16_bits_are_refused() {
        let settings = BakeSettings { cell_height: 1.0 / 64.0, ..BakeSettings::CHARACTER };
        let refused = bake_tile(&Ground::default(), [0, 0], &settings);
        assert!(matches!(refused, Err(NavBakeError::RowsTooFine { .. })), "{refused:?}");
    }

    /// A square of ground, `half` metres to each side of the origin, at height `y`, wound up.
    fn ground(half: f32, y: f32) -> Vec<Triangle> {
        let (a, b, c, d) = ([-half, y, -half], [-half, y, half], [half, y, half], [half, y, -half]);
        vec![[a, b, c], [a, c, d]]
    }

    #[test]
    fn ground_past_the_rows_is_refused_and_only_where_it_counts() {
        let settings = BakeSettings::CHARACTER;
        let mountain = ground(1.0, ROWS.1 + 100.0).into_iter().map(|t| t.map(|[x, y, z]| [x + 500.0, y, z]));
        let triangles: Vec<Triangle> = ground(8.0, 0.0).into_iter().chain(mountain).collect();
        let near = ([-1, -1], [0, 0]);
        bake(&triangles, near, &settings).expect("past the bounds, a mountain's height doesn't matter");
        let refused = bake(&triangles, ([-1, -1], [40, 0]), &settings);
        assert!(matches!(refused, Err(NavBakeError::OutOfRows { .. })), "{refused:?}");
    }

    /// Two bakes of what differs in one tile's worth of triangles: the second bakes only tiles those reach,
    /// and the mesh is what a whole bake makes, which is the promise a cache can break quietly.
    #[test]
    fn a_change_rebakes_only_the_tiles_it_reaches_and_comes_to_the_same_bytes() {
        let dir = crate::test_util::TempDir::new("nav-tile-cache");
        let cache = Cache::new(dir.path());
        let settings = BakeSettings::CHARACTER;
        let bounds = ([-4, -4], [3, 3]);
        let mut triangles = ground(64.0, 0.0);
        let first =
            bake_cached(&Ground::solids(&triangles), bounds, &settings, Some(&cache)).expect("it bakes");
        assert_eq!(first.stats.tiles_cached, 0);
        assert_eq!(first.stats.tiles_read, 64);

        let again =
            bake_cached(&Ground::solids(&triangles), bounds, &settings, Some(&cache)).expect("it bakes");
        assert_eq!(again.stats.tiles_cached, 64, "nothing changed, and nothing bakes");
        assert_eq!(again.mesh, first.mesh);

        // A platform well inside tile (0, 0), its borders staying in it, with room to walk under.
        let (low, high) = (4.0, 8.0);
        let top = 2.0;
        let (a, b, c, d) = ([low, top, low], [low, top, high], [high, top, high], [high, top, low]);
        triangles.extend([[a, b, c], [a, c, d]]);
        let edited =
            bake_cached(&Ground::solids(&triangles), bounds, &settings, Some(&cache)).expect("it bakes");
        assert_eq!(edited.stats.tiles_cached, 63, "only what the platform reaches");
        assert_eq!(edited.mesh, bake(&triangles, bounds, &settings).expect("it bakes").mesh);
        assert_ne!(edited.mesh, first.mesh);
    }

    /// Nothing but a tile's own triangles and settings say what's in it, or a cache would hand out a
    /// tile baked for something else.
    #[test]
    fn a_tiles_key_holds_its_place_its_settings_and_its_triangles() {
        let settings = BakeSettings::CHARACTER;
        let triangles = ground(1.0, 0.0);
        let solids = Ground::solids(&triangles);
        let key = tile_key([0, 0], &solids, &settings);
        assert_eq!(key, tile_key([0, 0], &solids, &settings));
        assert_ne!(key, tile_key([1, 0], &solids, &settings));
        assert_ne!(key, tile_key([0, 1], &solids, &settings));
        assert_ne!(key, tile_key([0, 0], &Ground::solids(&ground(1.0, 0.5)), &settings));
        assert_ne!(key, tile_key([0, 0], &solids, &BakeSettings { climb: 0.2, ..settings }));
        // The same triangles rolling or kept off, rather than solid, or split between them, are other tiles.
        let [first, second] = [vec![triangles[0]], vec![triangles[1]]];
        let keys = [
            key,
            tile_key([0, 0], &Ground { rolling: triangles.clone(), ..Ground::default() }, &settings),
            tile_key([0, 0], &Ground { kept_off: triangles.clone(), ..Ground::default() }, &settings),
            tile_key(
                [0, 0],
                &Ground { solids: first.clone(), kept_off: second.clone(), ..Ground::default() },
                &settings,
            ),
            tile_key(
                [0, 0],
                &Ground { solids: first.clone(), rolling: second.clone(), ..Ground::default() },
                &settings,
            ),
            tile_key([0, 0], &Ground { rolling: first, kept_off: second, ..Ground::default() }, &settings),
        ];
        for (index, key) in keys.iter().enumerate() {
            assert!(!keys[..index].contains(key), "key {index}");
        }
    }

    /// Ground kept off stands where it is, unwalked: a square of it in a floor has no polygon over it, and hides
    /// the floor under it, where the same square left out of the floor lets that floor through.
    #[test]
    fn ground_kept_off_is_solid_and_walked_round() {
        let settings = BakeSettings::CHARACTER;
        let bounds = ([-1, -1], [0, 0]);
        // A floor of 1 m squares, 12 m a side, and a lower floor 0.25 m under all of it.
        let square = |i: i32, j: i32, y: f32| {
            let (x, z) = (i as f32, j as f32);
            let (a, b, c, d) = ([x, y, z], [x, y, z + 1.0], [x + 1.0, y, z + 1.0], [x + 1.0, y, z]);
            [[a, b, c], [a, c, d]]
        };
        let kept = |i: i32, j: i32| (-2..1).contains(&i) && (-2..1).contains(&j);
        let (mut floor, mut kept_off) = (Vec::new(), Vec::new());
        for j in -6..6 {
            for i in -6..6 {
                let into = if kept(i, j) { &mut kept_off } else { &mut floor };
                into.extend(square(i, j, 0.0));
            }
        }
        let under: Vec<Triangle> = ground(6.0, -0.25);
        let walked: Vec<Triangle> = floor.iter().chain(&under).copied().collect();
        let ground = Ground { solids: walked.clone(), kept_off, ..Ground::default() };
        let baked = bake_cached(&ground, bounds, &settings, None).expect("it bakes");
        assert_eq!(baked.stats.triangles, ground.len());
        let bytes = baked.mesh.to_cooked().expect("it writes");
        let mesh = NavMesh::read(&bytes).expect("it reads");
        let graph = sapphire_nav::NavGraph::new(mesh);
        // No polygon reaches over the 3 m square of kept-off ground, [-2, 1] on both axes, nor stands on the floor
        // under it. Its edge's cells may go either way, and erosion holds the rest a radius off.
        let edge = 0.01;
        for polygon in 0..graph.polygon_count() as u32 {
            let corners: Vec<Vec3> = graph.polygon(polygon).collect();
            assert!(
                corners.iter().all(|corner| corner.y > -0.1),
                "{polygon} is under the floor: {corners:?}"
            );
            let over = (0..=60).flat_map(|k| (0..=60).map(move |l| (k, l))).find(|&(k, l)| {
                let at = |n: i32| -2.0 + edge + (3.0 - 2.0 * edge) * n as f32 / 60.0;
                over_xz(&corners, at(k), at(l))
            });
            assert!(over.is_none(), "polygon {polygon} reaches over the ground kept off: {corners:?}");
        }
        // Left out of the floor rather than kept off, the square opens onto the floor under it, a climb down.
        let opened = bake(&walked, bounds, &settings).expect("it bakes");
        let low = opened.mesh.vertices.iter().map(|vertex| vertex[1]).min().expect("it has corners");
        let floor = baked.mesh.vertices.iter().map(|vertex| vertex[1]).min().expect("it has corners");
        assert!(low < floor, "a hole shows the ground under it, where ground kept off doesn't");
    }

    /// Rolling ground's polygons are flagged as the ground's, and a collider's beside it aren't; over a bowl, a
    /// plane's height stands metres off the ground, which is why the flag's there.
    #[test]
    fn rolling_ground_bakes_polygons_flagged_as_the_grounds() {
        let settings = BakeSettings::CHARACTER;
        let bounds = ([-1, -1], [0, 0]);
        // A bowl 28 m across and 4 m deep, in 1 m squares, each cut on its −X −Z to +X +Z diagonal.
        let height = |x: f32, z: f32| (x * x + z * z) / 49.0;
        let corner = |x: i32, z: i32| [x as f32, height(x as f32, z as f32), z as f32];
        let mut bowl = Vec::new();
        for z in -14..14 {
            for x in -14..14 {
                let (a, b, c, d) = (corner(x, z), corner(x, z + 1), corner(x + 1, z + 1), corner(x + 1, z));
                bowl.extend([[a, b, c], [a, c, d]]);
            }
        }
        let farthest = |ground: &Ground| {
            let baked = bake_cached(ground, bounds, &settings, None).expect("it bakes");
            let bytes = baked.mesh.to_cooked().expect("it writes");
            let mesh = NavMesh::read(&bytes).expect("it reads");
            let flagged = (0..mesh.polygon_count()).filter(|&polygon| mesh.is_ground(polygon)).count();
            let graph = sapphire_nav::NavGraph::new(mesh);
            let mut farthest = 0.0f32;
            for k in -50..=50 {
                for l in -50..=50 {
                    let (x, z) = (k as f32 * 0.25, l as f32 * 0.25);
                    let reach = sapphire_nav::Reach { across: 0.0, vertical: 1000.0 };
                    if let Some(on) = graph.locate(Vec3::new(x, height(x, z), z), reach) {
                        farthest = farthest.max((on.position.y - height(x, z)).abs());
                    }
                }
            }
            (farthest, graph.polygon_count(), flagged)
        };
        let (planes, polygons, flagged) = farthest(&Ground { rolling: bowl.clone(), ..Ground::default() });
        assert_eq!(flagged, polygons, "every rolling polygon is the ground's");
        assert!(planes > 1.0, "a plane stands {planes} m off the bowl");
        let (_, polygons, flagged) = farthest(&Ground::solids(&bowl));
        assert!(polygons > 0 && flagged == 0, "no solid's polygon is");
        // A box on rolling ground: its top is a collider's floor, not the ground's.
        let top = |x: f32, z: f32| [x, 6.0, z];
        let lid = vec![
            [top(-3.0, -3.0), top(-3.0, 3.0), top(3.0, 3.0)],
            [top(-3.0, -3.0), top(3.0, 3.0), top(3.0, -3.0)],
        ];
        let both = Ground { solids: lid, rolling: bowl, ..Ground::default() };
        let baked = bake_cached(&both, bounds, &settings, None).expect("it bakes");
        let bytes = baked.mesh.to_cooked().expect("it writes");
        let mesh = NavMesh::read(&bytes).expect("it reads");
        let graph = sapphire_nav::NavGraph::new(mesh);
        let reach = sapphire_nav::Reach { across: 0.0, vertical: 0.5 };
        let on_lid = graph.locate(Vec3::new(0.0, 6.0, 0.0), reach).expect("the lid is walked");
        assert!(!mesh.is_ground(on_lid.polygon as usize), "the lid's polygon is a collider's");
    }

    /// Whether `(x, z)` is inside a convex polygon on the XZ plane, whichever way it winds.
    fn over_xz(corners: &[Vec3], x: f32, z: f32) -> bool {
        let sides: Vec<f32> = (0..corners.len())
            .map(|i| {
                let (a, b) = (corners[i], corners[(i + 1) % corners.len()]);
                (b.x - a.x) * (z - a.z) - (b.z - a.z) * (x - a.x)
            })
            .collect();
        sides.iter().all(|&side| side > 0.0) || sides.iter().all(|&side| side < 0.0)
    }

    #[test]
    fn a_tile_survives_the_cache() {
        let tile = Tile {
            coord: [-3, 4],
            polygons: vec![TilePolygon {
                corners: vec![[0, 1, 2], [3, 4, 5], [6, 7, 8]],
                across: vec![Across::Wall, Across::Polygon(7), Across::Seam(Seam::HighZ)],
                ground: true,
            }],
            cell_exact: true,
            holes_lost: 2,
        };
        let some = Some(tile);
        let bytes = postcard::to_allocvec(&some).expect("it encodes");
        assert_eq!(postcard::from_bytes::<Option<Tile>>(&bytes).expect("it decodes"), some);
    }
}
