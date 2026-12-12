//! A zone's faces for a wall stroke's casts (M6 G11): its colliders' `World` solids and its terrain's height field,
//! as the physics stands them, for a generator that hangs vines and for the content check that asks whether a
//! document's vines still hang on one ([`wall::hangs_on`](sapphire_zone::foliage::wall::hangs_on)).
//!
//! A cast is against each triangle's outer side, by `f64` products and sums, the nearest first. Colliders are
//! [`crate::nav::colliders_to_triangles`]'s, every one tried: a check's few casts need no tree. Terrain's are its
//! squares' two triangles ([`SQUARE_TRIANGLES`]) under the cast, less its holes.

use sapphire_colliders::{ColliderSet, Group};
use sapphire_zone::foliage::wall::{Face, FacePoint};
use sapphire_zone::terrain::{CookedTerrainField, SQUARE_TRIANGLES, metres};

use super::ZoneCookError;
use crate::nav::{self, Triangle};

/// A zone's colliders and terrain as faces (see the [module docs](self)).
pub struct Faces {
    colliders: Vec<Triangle>,
    terrain: Option<CookedTerrainField>,
}

impl Faces {
    /// The faces of a cooked collider set, if the zone has one, and of its terrain's field, if it has one.
    pub fn new(colliders: Option<&[u8]>, terrain: Option<CookedTerrainField>) -> Result<Self, ZoneCookError> {
        let colliders = match colliders {
            Some(bytes) => {
                let set = ColliderSet::from_cooked(bytes).map_err(|error| {
                    ZoneCookError::invalid("colliders", format!("they don't read: {error}"))
                })?;
                nav::colliders_to_triangles(&set, Group::World.mask())
            }
            None => Vec::new(),
        };
        Ok(Self { colliders, terrain })
    }
}

/// How far along `along` from `from` a cast meets the outer side of a triangle, and its normal.
fn meets([a, b, c]: &Triangle, from: [f64; 3], along: [f64; 3]) -> Option<(f64, [f64; 3])> {
    let sub = |p: [f32; 3], q: [f64; 3]| -> [f64; 3] { std::array::from_fn(|i| f64::from(p[i]) - q[i]) };
    let cross = |u: [f64; 3], v: [f64; 3]| {
        [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]]
    };
    let dot = |u: [f64; 3], v: [f64; 3]| u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
    let (a, b, c) = (sub(*a, from), sub(*b, from), sub(*c, from));
    let edge = |p: [f64; 3], q: [f64; 3]| -> [f64; 3] { std::array::from_fn(|i| q[i] - p[i]) };
    let normal = cross(edge(a, b), edge(a, c));
    let facing = dot(normal, along);
    if facing >= 0.0 {
        return None;
    }
    let distance = dot(normal, a) / facing;
    // Through it, edges included: the cast on the inner side of each edge's plane.
    let inside = |p: [f64; 3], q: [f64; 3]| dot(cross(p, q), along) <= 0.0;
    (distance >= 0.0 && inside(a, b) && inside(b, c) && inside(c, a)).then_some((distance, normal))
}

impl Face for Faces {
    fn cast(&self, from: [f32; 3], along: [f32; 3], reach: f32) -> Option<FacePoint> {
        let (start, way) = (from.map(f64::from), along.map(f64::from));
        let length = (way[0] * way[0] + way[1] * way[1] + way[2] * way[2]).sqrt();
        if length.is_nan() || length <= 0.0 {
            return None;
        }
        let way = way.map(|value| value / length);
        let mut best: Option<(f64, [f64; 3])> = None;
        let mut take = |triangle: &Triangle| {
            if let Some(hit) = meets(triangle, start, way)
                && hit.0 <= f64::from(reach)
                && best.is_none_or(|(nearest, _)| hit.0 < nearest)
            {
                best = Some(hit);
            }
        };
        self.colliders.iter().for_each(&mut take);
        if let Some(field) = &self.terrain {
            let end: [f32; 3] = std::array::from_fn(|i| (start[i] + way[i] * f64::from(reach)) as f32);
            squares_under(field, from, end).iter().for_each(&mut take);
        }
        best.map(|(distance, normal)| FacePoint {
            position: std::array::from_fn(|i| (start[i] + way[i] * distance) as f32),
            normal: normal.map(|value| value as f32),
        })
    }
}

/// The triangles of `field`'s squares that the box over the ground from `from` to `to` meets, in world space.
fn squares_under(field: &CookedTerrainField, from: [f32; 3], to: [f32; 3]) -> Vec<Triangle> {
    let squares = field.side as i64 - 1;
    let square = |at: f32| (at / field.spacing).floor() as i64;
    let span = |axis: usize| square(from[axis].min(to[axis]))..=square(from[axis].max(to[axis]));
    let mut triangles = Vec::new();
    for z in span(2) {
        for x in span(0) {
            let coord = [x.div_euclid(squares) as i32, z.div_euclid(squares) as i32];
            let Ok(cell) = field.cells.binary_search_by_key(&coord, |cell| cell.coord) else { continue };
            let cell = &field.cells[cell];
            let (i, j) = (x.rem_euclid(squares) as u32, z.rem_euclid(squares) as u32);
            let bit = (j * (field.side - 1) + i) as usize;
            if cell.holes[bit / 32] >> (bit % 32) & 1 == 1 {
                continue;
            }
            let corner = |[di, dj]: [u32; 2]| {
                let height = cell.heights[((j + dj) * field.side + i + di) as usize];
                [
                    (x + i64::from(di)) as f32 * field.spacing,
                    metres(height, field.height_min, field.height_max),
                    (z + i64::from(dj)) as f32 * field.spacing,
                ]
            };
            triangles.extend(SQUARE_TRIANGLES.map(|triangle| triangle.map(corner)));
        }
    }
    triangles
}

#[cfg(test)]
mod tests {
    use sapphire_zone::foliage::wall::{self, WallBrush};
    use sapphire_zone::terrain::CookedFieldCell;

    use super::*;

    /// One 20 m cell of terrain: a 6 m cliff between x = 10 and 11 looking west, flat either side, with a hole
    /// through it in the square at z = 12.
    fn cliff() -> CookedTerrainField {
        let side: u32 = 21;
        let heights = (0..side * side).map(|index| if index % side > 10 { 60_000 } else { 0 }).collect();
        let mut holes = vec![0u32; ((side - 1) * (side - 1)).div_ceil(32) as usize];
        let hole = (12 * (side - 1) + 10) as usize;
        holes[hole / 32] |= 1 << (hole % 32);
        let cell = CookedFieldCell { coord: [0, 0], heights, holes };
        CookedTerrainField { spacing: 1.0, side, height_min: 0.0, height_max: 6.553_5, cells: vec![cell] }
    }

    /// A wall stroke hangs vines on a terrain's cliff, half a metre in where its face slopes, turned out of it, and
    /// none over the hole or on the flat ground beside it.
    #[test]
    fn a_wall_stroke_hangs_vines_on_a_terrains_cliff() {
        let field = cliff();
        let faces = Faces::new(None, Some(field.clone())).expect("small");
        let brush =
            WallBrush { from: [9.0, 3.0, 2.5], to: [9.0, 3.0, 17.5], toward: [1.0, 0.0, 0.0], spacing: 1.0 };
        let vines = wall::paint(&faces, &brush).expect("paints");
        assert_eq!(vines.len(), 15, "one a metre but over the hole: {vines:?}");
        for vine in &vines {
            let [x, y, z] = vine.position;
            assert!((x - 10.5).abs() < 1e-3 && (y - 3.0).abs() < 1e-3, "half way up the face: {vine:?}");
            assert!(
                (y - field.height_at(x, z).expect("on it")).abs() < 2e-2,
                "where the ground stands: {vine:?}"
            );
            assert_eq!(vine.yaw, 192, "out of the face, toward -X");
            assert!(wall::hangs_on(&faces, vine));
        }
        let down =
            WallBrush { from: [3.0, 1.0, 3.0], to: [3.0, 1.0, 9.0], toward: [0.0, -1.0, 0.0], spacing: 1.0 };
        assert!(wall::paint(&faces, &down).expect("paints").is_empty(), "the flat ground takes none");
        let gone = Faces::new(None, None).expect("bare");
        assert!(vines.iter().all(|vine| !wall::hangs_on(&gone, vine)), "no face, no vine on one");
    }
}
