//! A zone's shelter tiles (M6 W6): where rain and snow stop, a `.sshelter` a cell (`town.shelter.2.-1.sshelter`),
//! cooked only for a zone that may see them fall: its weather plan may show a state that lets rain or snow fall
//! (`sapphire_tod::weather::WeatherState::lets_fall`), or its document asks for shelter (`shelter: true`, a zone a
//! tool's or a trip's weather may rain on). The format is `sapphire_zone::shelter`'s.
//!
//! # Which cells
//!
//! Each the `.szone` lists for what stands in it, and each a mesh of theirs reaches ([`reached`]): a roof stands in
//! one cell and stops the rain in the next, whether or not that one holds anything. A mesh reaches no further than a
//! cell past its own (`sapphire_zone::Grid::overreach`), but how far isn't known until it has cooked. So the plan
//! holds a tile for each of the nine cells about one with a mesh ([`about`]), and once the meshes have cooked, those
//! whose texels no mesh's box is over are left out: they cook nothing, and the `.szone` doesn't name them
//! ([`super::ZonePlan::settle_shelter`]). The backdrop's meshes, a ground or a range of hills, ask for no tile of
//! their own, as they'd ask for one of every cell in sight. A tile measures them all the same.
//!
//! # What occludes
//!
//! What the zone draws, as its reflection probes see it ([`crate::reflections::placed_meshes`]): its places'
//! merged meshes and its instances, read cooked and placed with `det`'s turns ([`crate::probes::scene`]). Not its
//! colliders, which leave a roof out wherever nothing walks on it. A texel holds the highest of their faces that
//! looks up over its centre, edges included, 0.5 m apart on the desktop cook and 1 m on the mobile one. A face's
//! height there and the test that the point is over it are `f64` products and sums of its corners with no root,
//! and each texel is its own question, so a tile's bytes are the same on any machine and any number of the cook's
//! threads ([`Occluders::tile`]).
//!
//! # Keys
//!
//! A tile's key holds its cell, the grid, the cook's texel, where each of the zone's instances stands (its mesh,
//! place, turn, rotation and scale, as the reflection probes' key holds them) and this writer's version, with each
//! mesh and its materials as dependencies by their keys, including the maps that determine foliage coverage.
//! A save to a light, a spawner or the weather leaves every tile alone. A moved placement or instance
//! recooks them all. Whether a zone has tiles at all is its document's and its weather's states' to say, and for which
//! cells its cooked meshes' too: the `.szone`'s key holds the cells and this writer's version, and the cook holds the
//! states it planned by to the ones it writes ([`crate::sources`]).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use sapphire_serialize::postcard;
use sapphire_zone::grid::{Bounds, CellCoord, Grid};
use sapphire_zone::shelter::{self, DESKTOP_TEXEL, MOBILE_TEXEL, ShelterTile};
use serde::Serialize;

use super::ZoneCookError;
use crate::cache::Stage;
use crate::cook::Cook;
use crate::probes::bake::BakeScene;

/// The `.sshelter` writer. Bump the version whenever it changes output for the same meshes and grid.
pub const SHELTER_COOKER: Stage = Stage { name: "sshelter", version: 2 };

/// A bucket's side, in metres: a texel's faces are found among its bucket's, within the tile alone.
const BUCKET: f64 = 4.0;

/// A texel's side on `cook`, in metres.
#[must_use]
pub fn texel(cook: Cook) -> f32 {
    match cook {
        Cook::Desktop => DESKTOP_TEXEL,
        Cook::Mobile => MOBILE_TEXEL,
    }
}

/// What keys a cell's tile in place of the zone's document.
#[derive(Serialize)]
struct ShelterRecipe {
    cell: [i32; 2],
    cell_size: f32,
    texel: f32,
    /// The hash of where every instance stands (`InstanceRecipe`s), which the meshes' keys don't hold.
    instances: [u8; 32],
}

/// The key's recipe of `cell`'s tile of a zone on `grid` on `cook`, `instances` the hash of where the zone's
/// instances stand (see the [module docs](self)).
#[must_use]
pub fn recipe(grid: Grid, cell: CellCoord, cook: Cook, instances: [u8; 32]) -> blake3::Hash {
    let recipe =
        ShelterRecipe { cell: [cell.x, cell.z], cell_size: grid.cell_size, texel: texel(cook), instances };
    blake3::hash(&postcard::to_allocvec(&recipe).expect("a shelter recipe always encodes"))
}

/// Whether a zone on `grid` can hold tiles on every cook: each a whole number of texels a side.
pub fn check_grid(grid: Grid) -> Result<(), ZoneCookError> {
    shelter::check_grid(grid).map_err(|problem| ZoneCookError::invalid("grid.cell_size", problem))
}

/// `cell` and the eight about it: every cell a mesh standing in `cell` may reach.
pub fn about(cell: CellCoord) -> impl Iterator<Item = CellCoord> {
    (-1..=1).flat_map(move |x| {
        (-1..=1).map(move |z| CellCoord { x: cell.x.saturating_add(x), z: cell.z.saturating_add(z) })
    })
}

/// Which of the cells [`about`] `cell` a mesh standing there reaches, `bounds` its box in the zone's space: those with
/// a texel, `texel` metres a side, whose centre the box is over. A floor that ends on an edge, or a trim a hand past
/// it, reaches none there.
pub fn reached(grid: Grid, cell: CellCoord, bounds: Bounds, texel: f32) -> impl Iterator<Item = CellCoord> {
    let (size, half) = (f64::from(grid.cell_size), f64::from(texel) / 2.0);
    let over = move |cell: i32, axis: usize| {
        let start = f64::from(cell) * size;
        f64::from(bounds.max[axis]) >= start + half && f64::from(bounds.min[axis]) <= start + size - half
    };
    about(cell).filter(move |cell| over(cell.x, 0) && over(cell.z, 2))
}

/// The faces of what a zone draws that look up, in `f64`, found by the cells they reach once (see the [module
/// docs](self)).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Occluders {
    triangles: Vec<[[f64; 3]; 3]>,
    /// The faces reaching each cell that has a tile, by index, ascending: a tile reads its own and no other's.
    by_cell: BTreeMap<CellCoord, Vec<u32>>,
}

impl Occluders {
    /// The faces of `scene` that look up, found for the `cells` of a zone on `grid`.
    #[must_use]
    pub fn from_scene(scene: &BakeScene, grid: Grid, cells: &[CellCoord]) -> Self {
        let corners =
            scene.triangles.iter().map(|triangle| triangle.positions.map(|corner| corner.to_array()));
        Self::new(corners, grid, cells)
    }

    /// The faces of `triangles` that look up, whose corners run anticlockwise seen from above, found for the
    /// `cells` of a zone on `grid`: each face under the cells its footprint's box reaches, edges included.
    pub fn new(triangles: impl IntoIterator<Item = [[f32; 3]; 3]>, grid: Grid, cells: &[CellCoord]) -> Self {
        let triangles: Vec<[[f64; 3]; 3]> = triangles
            .into_iter()
            .map(|triangle| triangle.map(|corner| corner.map(f64::from)))
            .filter(|corners| up(corners) > 0.0 && corners.iter().flatten().all(|value| value.is_finite()))
            .collect();
        let size = f64::from(grid.cell_size);
        let wanted: std::collections::BTreeSet<CellCoord> = cells.iter().copied().collect();
        let mut by_cell: BTreeMap<CellCoord, Vec<u32>> = BTreeMap::new();
        for (index, corners) in triangles.iter().enumerate() {
            let (min, max) = footprint(corners);
            // A cell's edges are its own and its neighbour's: a face touching one reaches both.
            // Restrict the span to representable cells before subtracting endpoints.
            let first = |value: f64| ((value / size).ceil() - 1.0).max(f64::from(i32::MIN)) as i64;
            let last = |value: f64| (value / size).floor().min(f64::from(i32::MAX)) as i64;
            let (x0, x1, z0, z1) = (first(min[0]), last(max[0]), first(min[1]), last(max[1]));
            if x1 < x0 || z1 < z0 {
                continue;
            }
            let reached = (x1 - x0 + 1).saturating_mul(z1 - z0 + 1);
            if reached <= wanted.len() as i64 {
                for x in x0..=x1 {
                    for z in z0..=z1 {
                        let cell = CellCoord { x: x as i32, z: z as i32 };
                        if wanted.contains(&cell) {
                            by_cell.entry(cell).or_default().push(index as u32);
                        }
                    }
                }
            } else {
                for &cell in &wanted {
                    let (x, z) = (i64::from(cell.x), i64::from(cell.z));
                    if (x0..=x1).contains(&x) && (z0..=z1).contains(&z) {
                        by_cell.entry(cell).or_default().push(index as u32);
                    }
                }
            }
        }
        Self { triangles, by_cell }
    }

    /// `cell`'s tile of a zone on `grid` at `texel` metres: each texel's height the highest face over its centre.
    /// A cell the occluders weren't found for is open sky.
    #[must_use]
    pub fn tile(&self, grid: Grid, cell: CellCoord, texel: f32) -> ShelterTile {
        let size = f64::from(grid.cell_size);
        let low = [f64::from(cell.x) * size, f64::from(cell.z) * size];
        let buckets = ((size / BUCKET).ceil() as i64).max(1);
        let bucket = |value: f64, low: f64| (((value - low) / BUCKET).floor() as i64).clamp(0, buckets - 1);
        // The faces over each bucket of the cell, by index, ascending.
        let mut over: BTreeMap<(i64, i64), Vec<u32>> = BTreeMap::new();
        for &index in self.by_cell.get(&cell).map_or(&[][..], Vec::as_slice) {
            let corners = &self.triangles[index as usize];
            let (min, max) = footprint(corners);
            if max[0] < low[0] || max[1] < low[1] || min[0] > low[0] + size || min[1] > low[1] + size {
                continue;
            }
            for x in bucket(min[0], low[0])..=bucket(max[0], low[0]) {
                for z in bucket(min[1], low[1])..=bucket(max[1], low[1]) {
                    over.entry((x, z)).or_default().push(index);
                }
            }
        }
        ShelterTile::rasterize(grid, cell, texel, |x, z| {
            let faces = over.get(&(bucket(x, low[0]), bucket(z, low[1]))).map_or(&[][..], Vec::as_slice);
            faces
                .iter()
                .filter_map(|&index| height_over(&self.triangles[index as usize], x, z))
                .reduce(f64::max)
        })
    }
}

/// The box of a face's footprint: its least and greatest x and z.
fn footprint(corners: &[[f64; 3]; 3]) -> ([f64; 2], [f64; 2]) {
    corners.iter().fold(([f64::MAX; 2], [f64::MIN; 2]), |(min, max), corner| {
        ([min[0].min(corner[0]), min[1].min(corner[2])], [max[0].max(corner[0]), max[1].max(corner[2])])
    })
}

/// Twice the area of a triangle's footprint, positive when its corners run anticlockwise from above: the y of
/// `(b − a) × (c − a)`.
fn up([a, b, c]: &[[f64; 3]; 3]) -> f64 {
    (b[2] - a[2]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[2] - a[2])
}

/// A face's height over `(x, z)`, if the point is over it, edges included.
fn height_over(&[a, b, c]: &[[f64; 3]; 3], x: f64, z: f64) -> Option<f64> {
    let side =
        |from: [f64; 3], to: [f64; 3]| (to[2] - from[2]) * (x - from[0]) - (to[0] - from[0]) * (z - from[2]);
    if side(a, b) < 0.0 || side(b, c) < 0.0 || side(c, a) < 0.0 {
        return None;
    }
    let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
    let normal = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
    Some(a[1] - (normal[0] * (x - a[0]) + normal[2] * (z - a[2])) / normal[1])
}

/// A zone's occluders, read by the first tile that cooks and shared by the rest.
#[derive(Default)]
pub struct SharedOccluders(Mutex<Option<Arc<Occluders>>>);

impl SharedOccluders {
    /// The occluders, read by `read` the first time.
    pub fn of<E>(&self, read: impl FnOnce() -> Result<Occluders, E>) -> Result<Arc<Occluders>, E> {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(occluders) = held.as_ref() {
            return Ok(Arc::clone(occluders));
        }
        let occluders = Arc::new(read()?);
        *held = Some(Arc::clone(&occluders));
        Ok(occluders)
    }
}

/// `cell`'s tile of a zone on `grid` on `cook` over `occluders`: the `.sshelter`'s bytes, read back through the
/// runtime's check.
pub fn cook(
    occluders: &Occluders,
    grid: Grid,
    cell: CellCoord,
    cook: Cook,
) -> Result<Vec<u8>, ZoneCookError> {
    let tile = occluders.tile(grid, cell, texel(cook));
    let cooked = tile.to_cooked()?;
    ShelterTile::read(&cooked)?;
    Ok(cooked.into_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The floor of a 16 m square at 0, a roof at 3.2 m over part of it (with its underside, which looks down), a
    /// ramp across a corner, and a face far wider than the cell: corners anticlockwise from above for a face that
    /// looks up.
    fn triangles() -> Vec<[[f32; 3]; 3]> {
        let quad = |x0: f32, z0: f32, x1: f32, z1: f32, y: f32| -> [[[f32; 3]; 3]; 2] {
            [[[x0, y, z0], [x0, y, z1], [x1, y, z1]], [[x0, y, z0], [x1, y, z1], [x1, y, z0]]]
        };
        let mut triangles = Vec::new();
        triangles.extend(quad(0.0, 0.0, 16.0, 16.0, 0.0));
        triangles.extend(quad(4.25, 2.0, 9.75, 7.5, 3.2));
        triangles.extend(quad(4.25, 2.0, 9.75, 7.5, 3.0).map(|[a, b, c]| [a, c, b]));
        triangles.push([[10.0, 0.0, 10.0], [10.0, 0.0, 16.0], [14.0, 2.0, 16.0]]);
        triangles.push([[10.0, 0.0, 10.0], [14.0, 2.0, 16.0], [14.0, 2.0, 10.0]]);
        triangles.push([[-900.0, -2.0, -900.0], [-900.0, -2.0, 900.0], [900.0, -2.0, 900.0]]);
        triangles
    }

    /// The highest face over `(x, z)` by brute force: every triangle, its barycentric weights and its corners'
    /// heights, in `f64`; a face that looks down is no shelter.
    fn brute(triangles: &[[[f32; 3]; 3]], x: f64, z: f64) -> Option<f64> {
        let mut highest: Option<f64> = None;
        for triangle in triangles {
            let [a, b, c] = triangle.map(|corner| corner.map(f64::from));
            let area = (b[2] - a[2]) * (c[0] - a[0]) - (b[0] - a[0]) * (c[2] - a[2]);
            if area <= 0.0 {
                continue;
            }
            let weight =
                |p: [f64; 3], q: [f64; 3]| ((q[2] - p[2]) * (x - p[0]) - (q[0] - p[0]) * (z - p[2])) / area;
            let (wa, wb, wc) = (weight(b, c), weight(c, a), weight(a, b));
            if wa < 0.0 || wb < 0.0 || wc < 0.0 {
                continue;
            }
            let y = wa * a[1] + wb * b[1] + wc * c[1];
            highest = Some(highest.map_or(y, |h| h.max(y)));
        }
        highest
    }

    #[test]
    fn a_tile_holds_the_highest_occluder_over_each_texel_as_brute_force_finds_it() {
        let triangles = triangles();
        let grid = Grid { cell_size: 16.0 };
        let cells = [CellCoord { x: -1, z: 2 }, CellCoord { x: 0, z: 0 }];
        let occluders = Occluders::new(triangles.iter().copied(), grid, &cells);
        for cook in Cook::ALL {
            for cell in [CellCoord { x: 0, z: 0 }, CellCoord { x: -1, z: 2 }] {
                let bytes = super::cook(&occluders, grid, cell, cook).expect("cooks");
                let tile = ShelterTile::read(&bytes).expect("reads");
                let side = tile.side.to_native();
                assert_eq!(side as f32 * texel(cook), 16.0);
                let origin = [cell.x as f32 * 16.0, cell.z as f32 * 16.0];
                let mut roofed = 0;
                for j in 0..side {
                    for i in 0..side {
                        let (x, z) = shelter::centre(origin, texel(cook), i, j);
                        let expected = shelter::encode_height(brute(&triangles, x, z));
                        assert_eq!(
                            tile.at(i, j),
                            expected,
                            "{cook:?} {cell:?} texel ({i}, {j}) at ({x}, {z})"
                        );
                        roofed += usize::from(expected == shelter::encode_height(Some(3.2)));
                    }
                }
                assert_eq!(roofed > 0, cell.x == 0, "{cook:?} {cell:?}: the roof shows where it stands");
            }
        }
    }

    #[test]
    fn an_extreme_face_checks_the_requested_cells_and_a_border_reaches_both_sides() {
        let grid = Grid { cell_size: 16.0 };
        let cells = [CellCoord { x: -1, z: 0 }, CellCoord { x: 0, z: 0 }];
        let huge = [[-1e25, 1.0, 0.0], [-1e25, 1.0, 1.0], [1e25, 1.0, 0.0]];
        let border = [[0.0, 2.0, 2.0], [0.0, 2.0, 3.0], [1.0, 2.0, 2.0]];
        let occluders = Occluders::new([huge, border], grid, &cells);
        for cell in cells {
            assert_eq!(occluders.by_cell[&cell], [0, 1]);
        }
    }

    #[test]
    fn a_tile_cooks_the_same_bytes_on_one_thread_or_eight() {
        let grid = Grid { cell_size: 16.0 };
        let cells: Vec<CellCoord> = (-1..3).flat_map(|x| (-1..3).map(move |z| CellCoord { x, z })).collect();
        let occluders = Occluders::new(triangles(), grid, &cells);
        let cooked = |cell: CellCoord| cook(&occluders, grid, cell, Cook::Desktop).expect("cooks");
        let alone: Vec<Vec<u8>> = cells.iter().map(|&cell| cooked(cell)).collect();
        let together: Vec<Vec<u8>> = std::thread::scope(|scope| {
            let handles: Vec<_> = (cells.chunks(cells.len() / 8))
                .map(|chunk| scope.spawn(|| chunk.iter().map(|&cell| cooked(cell)).collect::<Vec<_>>()))
                .collect();
            handles.into_iter().flat_map(|handle| handle.join().expect("a thread")).collect()
        });
        assert_eq!(alone, together);
    }

    #[test]
    fn a_box_reaches_the_cells_it_is_over_a_texels_centre_of() {
        let grid = Grid { cell_size: 16.0 };
        let cell = CellCoord { x: 0, z: -1 };
        let reached = |min: [f32; 2], max: [f32; 2], texel: f32| -> Vec<[i32; 2]> {
            let bounds = Bounds { min: [min[0], -1.0, min[1]], max: [max[0], 4.0, max[1]] };
            reached(grid, cell, bounds, texel).map(|cell| [cell.x, cell.z]).collect()
        };
        assert_eq!(reached([2.0, -9.0], [5.0, -3.0], 0.5), [[0, -1]], "inside its own");
        assert_eq!(reached([0.0, -16.0], [16.0, 0.0], 0.5), [[0, -1]], "a floor to its cell's edges");
        // 0.3 m over two edges: past the first centre at 0.5 m texels, short of it at 1 m.
        assert_eq!(reached([8.0, -4.0], [16.3, 0.3], 0.5), [[0, -1], [0, 0], [1, -1], [1, 0]]);
        assert_eq!(reached([8.0, -4.0], [16.3, 0.3], 1.0), [[0, -1]]);
        assert_eq!(
            reached([-0.25, -16.25], [16.25, 0.25], 0.5).len(),
            9,
            "a centre on its box's edge is under it"
        );
        assert_eq!(reached([16.5, -4.0], [18.0, -2.0], 0.5), [[1, -1]], "standing off its own cell");
    }

    #[test]
    fn a_grid_must_hold_whole_texels_on_both_cooks() {
        assert!(check_grid(Grid { cell_size: 64.0 }).is_ok());
        let message = check_grid(Grid { cell_size: 10.25 }).expect_err("a quarter metre over").to_string();
        assert!(message.contains("shelter texels"), "{message}");
    }
}
