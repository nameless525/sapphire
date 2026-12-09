//! The sea's ring grid (M6 H1b): where its rings stand about the camera and the indices they draw by, the CPU half
//! of `ocean_grid.wgsl` (whose header has the vertices' side).
//!
//! - **Rings:** ring `k`'s squares are the tier's innermost side times `2^k`, `cells` of them a side. Its middle is
//!   the eye snapped down to twice its side, so its corner, `cells / 2` squares from the middle, is a whole number of
//!   twice its side too: its outer edge lies on the next ring's lattice. Ring 0 is whole; each ring after it leaves
//!   a hole of `cells / 2` of its squares where the ring inside it lies, which starts `cells / 4` squares in, or one
//!   more along an axis where the inner ring's middle snapped a square further on. So four holes, and one draw a
//!   ring through one index buffer: the whole ring's range, each hole's, and the skirt's.
//! - **No vertex buffer:** a vertex is its index into the ring's `(cells + 1)²` lattice, then the skirt's `4 cells`
//!   far points, so the grid's indices fit 16 bits on every tier. The one buffer per draw is the ring's corner, side
//!   and whether a coarser ring meets it, an instance's 16 bytes.
//! - **Winding:** counter-clockwise from above, as the cooked lakes' meshes, so the surface's pipeline culls what
//!   looks down and the underside's what looks up.

use std::ops::Range;

use glam::Vec3;

/// The most rings a tier may ask for.
pub const MAX_RINGS: usize = 8;

/// How far the skirt runs from the rings' middle, metres (`ocean_grid.wgsl`'s `OCEAN_HORIZON`).
pub(crate) const HORIZON: f32 = 50_000.0;

/// A ring's instance: its −X −Z corner (x, z), its squares' side, and 1 where a coarser ring meets its outer edge
/// (`ocean_grid.wgsl`'s `ring`).
pub(crate) type RingRecord = [f32; 4];

/// The bytes of a ring's record.
pub(crate) const RING_BYTES: u64 = size_of::<RingRecord>() as u64;

/// The grid's indices for rings of `cells` squares a side, and where each draw's lie in them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GridIndices {
    pub indices: Vec<u16>,
    /// The whole ring's (ring 0's).
    pub whole: Range<u32>,
    /// A ring with a hole, by where the hole lies: `x + 2 z`, each 0 at `cells / 4` squares in, 1 a square further.
    pub holes: [Range<u32>; 4],
    /// The horizon skirt's, drawn with the outermost ring's record.
    pub skirt: Range<u32>,
}

impl GridIndices {
    /// Every range for rings of `cells` squares a side (a multiple of 4).
    pub fn new(cells: u32) -> Self {
        let side = cells + 1;
        let vertex = |i: u32, j: u32| (j * side + i) as u16;
        let mut indices = Vec::new();
        let cover = |indices: &mut Vec<u16>, hole: Option<(u32, u32)>| {
            let start = indices.len() as u32;
            for j in 0..cells {
                for i in 0..cells {
                    let inside = hole.is_some_and(|(x, z)| {
                        (x..x + cells / 2).contains(&i) && (z..z + cells / 2).contains(&j)
                    });
                    if inside {
                        continue;
                    }
                    let (a, b, c, d) =
                        (vertex(i, j), vertex(i + 1, j), vertex(i, j + 1), vertex(i + 1, j + 1));
                    // The +X +Z corner's square is cut on its other diagonal: there both its odd border vertices
                    // stand on their neighbours away from the corner (`ocean_grid.wgsl`), which would leave `a c b`
                    // three points on a line, a sliver a storm opens.
                    if (i, j) == (cells - 1, cells - 1) {
                        indices.extend_from_slice(&[a, c, d, a, d, b]);
                    } else {
                        indices.extend_from_slice(&[a, c, b, b, c, d]);
                    }
                }
            }
            start..indices.len() as u32
        };
        let whole = cover(&mut indices, None);
        let holes = [(0, 0), (1, 0), (0, 1), (1, 1)]
            .map(|(x, z)| cover(&mut indices, Some((cells / 4 + x, cells / 4 + z))));
        // The skirt: each border edge, clockwise from the −X −Z corner as `ocean_grid.wgsl` numbers its far points,
        // to its two far points.
        let border = |t: u32| {
            let along = t % cells;
            match t / cells {
                0 => vertex(along, 0),
                1 => vertex(cells, along),
                2 => vertex(cells - along, cells),
                _ => vertex(0, cells - along),
            }
        };
        let far = |t: u32| (side * side + t % (4 * cells)) as u16;
        let start = indices.len() as u32;
        for t in 0..4 * cells {
            let (a, b) = (border(t), border((t + 1) % (4 * cells)));
            indices.extend_from_slice(&[a, far(t + 1), far(t), a, b, far(t + 1)]);
        }
        let skirt = start..indices.len() as u32;
        Self { indices, whole, holes, skirt }
    }

    /// The range [`Rings::ranges`] names: 0 the whole ring's, `1 +` a hole's.
    pub fn range(&self, place: u8) -> Range<u32> {
        match place {
            0 => self.whole.clone(),
            hole => self.holes[usize::from(hole - 1) % 4].clone(),
        }
    }
}

/// Where the rings stand this frame: each one's record and the range it draws, innermost first.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Rings {
    pub records: [RingRecord; MAX_RINGS],
    /// Each ring's place among [`GridIndices`]' ranges: 0 whole, then `1 + ` a hole's.
    pub ranges: [u8; MAX_RINGS],
    pub count: usize,
}

impl Rings {
    /// `count` rings of `cells` squares a side, the innermost's `spacing` metres, about `eye`.
    pub fn about(eye: Vec3, count: usize, cells: u32, spacing: f32) -> Self {
        let mut rings = Self { count: count.min(MAX_RINGS), ..Self::default() };
        let mut inner_middle = [0.0_f32; 2];
        for k in 0..rings.count {
            let step = spacing * (1u32 << k) as f32;
            let snap = |at: f32| (at / (2.0 * step)).floor() * (2.0 * step);
            let middle = [snap(eye.x), snap(eye.z)];
            let corner = middle.map(|at| at - (cells / 2) as f32 * step);
            let coarser = if k + 1 < rings.count { 1.0 } else { 0.0 };
            rings.records[k] = [corner[0], corner[1], step, coarser];
            rings.ranges[k] = if k == 0 {
                0
            } else {
                // The inner ring's middle is this one's or a square of this one further on.
                let shift = |axis: usize| u8::from(inner_middle[axis] > middle[axis]);
                1 + shift(0) + 2 * shift(1)
            };
            inner_middle = middle;
        }
        rings
    }
}

/// The distinct vertices a frame's rings of `cells` squares a side and their skirt draw: the first ring's lattice,
/// each later ring's without its hole's inside, and the skirt's far points.
pub(crate) fn vertices_drawn(rings: usize, cells: u32) -> u64 {
    let lattice = u64::from(cells + 1).pow(2);
    let hole_inside = u64::from(cells / 2 - 1).pow(2);
    let later = rings.saturating_sub(1) as u64;
    lattice + later * (lattice - hole_inside) + 4 * u64::from(cells)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where index `index` of a ring stands, in squares from its corner (the skirt's far points far out), as
    /// `ocean_grid.wgsl` stands it.
    fn lattice(index: u16, cells: u32) -> [f32; 2] {
        let (index, side) = (u32::from(index), cells + 1);
        if index < side * side {
            return [(index % side) as f32, (index / side) as f32];
        }
        let t = index - side * side;
        let along = t % cells;
        let at = match t / cells {
            0 => [along, 0],
            1 => [cells, along],
            2 => [cells - along, cells],
            _ => [0, cells - along],
        };
        let half = cells as f32 / 2.0;
        at.map(|value| half + (value as f32 - half) * 1000.0)
    }

    /// Twice a triangle's area seen from above, positive when it winds counter-clockwise there (x right, z down the
    /// screen).
    fn turn(cells: u32, triangle: &[u16]) -> f32 {
        let [a, b, c] = [triangle[0], triangle[1], triangle[2]].map(|index| lattice(index, cells));
        -((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]))
    }

    #[test]
    fn every_triangle_winds_counter_clockwise_from_above_and_fits_sixteen_bits() {
        for cells in [16, 32, 48, 64] {
            let grid = GridIndices::new(cells);
            for range in std::iter::once(&grid.whole).chain(&grid.holes).chain(std::iter::once(&grid.skirt)) {
                let triangles = &grid.indices[range.start as usize..range.end as usize];
                for triangle in triangles.chunks(3) {
                    assert!(turn(cells, triangle) > 0.0, "{cells}: {triangle:?}");
                }
            }
            let side = cells + 1;
            assert!(grid.indices.iter().all(|&index| u32::from(index) < side * side + 4 * cells));
        }
    }

    /// Where an inner ring's odd border vertices stand on their neighbours before them (`ocean_grid.wgsl`'s rule),
    /// every triangle of three distinct points is still a real one at rest, never a sliver of three points on a line,
    /// and winds counter-clockwise from above; the rest fold to a point or a line of repeated points. The triangles
    /// left still close the ring: each edge is drawn once a way, and inside the ring once each way, so no edge has a
    /// vertex standing on it (no T-junction) and no square is covered twice.
    #[test]
    fn no_collapsed_triangle_is_a_sliver() {
        for cells in [16, 32, 48, 64] {
            let grid = GridIndices::new(cells);
            let collapsed = |index: u16| {
                let [i, j] = lattice(index, cells).map(|value| value as i64);
                let edge = |at: i64| at == 0 || at == i64::from(cells);
                if edge(i) && j % 2 == 1 {
                    [i, j - 1]
                } else if edge(j) && i % 2 == 1 {
                    [i - 1, j]
                } else {
                    [i, j]
                }
            };
            // Whether an edge lies along a side of the square from `low`, `size` a side.
            let along = |p: [i64; 2], q: [i64; 2], low: [i64; 2], size: i64| {
                (0..2).any(|axis| {
                    let other = 1 - axis;
                    p[axis] == q[axis]
                        && (p[axis] == low[axis] || p[axis] == low[axis] + size)
                        && [p[other], q[other]]
                            .iter()
                            .all(|&at| (low[other]..=low[other] + size).contains(&at))
                })
            };
            let ring = i64::from(cells);
            let holes = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(x, z)| Some([ring / 4 + x, ring / 4 + z]));
            for (range, hole) in std::iter::once((&grid.whole, None)).chain(grid.holes.iter().zip(holes)) {
                let mut edges = std::collections::HashMap::new();
                for triangle in grid.indices[range.start as usize..range.end as usize].chunks(3) {
                    let [a, b, c] = [0, 1, 2].map(|k| collapsed(triangle[k]));
                    if a == b || b == c || a == c {
                        continue;
                    }
                    let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
                    assert!(area != 0, "{cells}: {triangle:?} lies on a line once collapsed");
                    assert!(area < 0, "{cells}: {triangle:?} winds clockwise from above once collapsed");
                    for (p, q) in [(a, b), (b, c), (c, a)] {
                        *edges.entry((p, q)).or_insert(0) += 1;
                    }
                }
                for (&(p, q), &count) in &edges {
                    assert_eq!(count, 1, "{cells}: the edge {p:?} to {q:?} is drawn {count} times one way");
                    let border =
                        along(p, q, [0, 0], ring) || hole.is_some_and(|low| along(p, q, low, ring / 2));
                    if !border {
                        assert_eq!(
                            edges.get(&(q, p)),
                            Some(&1),
                            "{cells}: the edge {p:?} to {q:?} has one side"
                        );
                    }
                }
            }
        }
    }

    /// A ring with a hole draws every square but the hole's `cells / 2` a side, which starts where its range says;
    /// the skirt draws two triangles a border edge.
    #[test]
    fn a_hole_leaves_out_the_inner_rings_squares_alone() {
        let cells = 16;
        let grid = GridIndices::new(cells);
        assert_eq!(grid.whole.len(), (cells * cells * 6) as usize);
        for (place, range) in grid.holes.iter().enumerate() {
            assert_eq!(range.len(), ((cells * cells - cells * cells / 4) * 6) as usize);
            let start = [cells / 4 + place as u32 % 2, cells / 4 + place as u32 / 2];
            let drawn = &grid.indices[range.start as usize..range.end as usize];
            for triangle in drawn.chunks(3) {
                let low = triangle
                    .iter()
                    .map(|&index| lattice(index, cells))
                    .fold([f32::MAX; 2], |low, at| [low[0].min(at[0]), low[1].min(at[1])]);
                let square = low.map(|value| value as u32);
                let inside =
                    (0..2).all(|axis| (start[axis]..start[axis] + cells / 2).contains(&square[axis]));
                assert!(!inside, "hole {place} draws its square {square:?}");
            }
        }
        assert_eq!(grid.skirt.len(), (4 * cells * 6) as usize);
    }

    /// Each ring's corner is a whole number of twice its side, its outer edge lies on the next ring's lattice and
    /// exactly round that ring's hole, wherever the eye stands, and the last ring has no coarser one.
    #[test]
    fn each_ring_fills_the_next_ones_hole_exactly() {
        let (cells, spacing) = (48_u32, 0.5_f32);
        for eye in [
            Vec3::ZERO,
            Vec3::new(13.7, 2.0, -201.3),
            Vec3::new(-0.26, 0.0, 999.9),
            Vec3::new(-517.0, 0.0, 3.1),
        ] {
            let rings = Rings::about(eye, 6, cells, spacing);
            for k in 0..rings.count {
                let [x, z, step, coarser] = rings.records[k];
                assert_eq!(step, spacing * (1 << k) as f32);
                for corner in [x, z] {
                    assert_eq!((corner / (2.0 * step)).fract(), 0.0, "{eye}: ring {k}'s corner {corner}");
                }
                // The eye stands inside the ring's middle half.
                let half = cells as f32 * step / 2.0;
                assert!((eye.x - (x + half)).abs() <= 2.0 * step && (eye.z - (z + half)).abs() <= 2.0 * step);
                assert_eq!(coarser, if k + 1 < rings.count { 1.0 } else { 0.0 });
                if k == 0 {
                    assert_eq!(rings.ranges[0], 0);
                    continue;
                }
                let [ix, iz, inner_step, _] = rings.records[k - 1];
                let place = rings.ranges[k] - 1;
                let hole = [
                    x + (cells / 4 + u32::from(place % 2)) as f32 * step,
                    z + (cells / 4 + u32::from(place / 2)) as f32 * step,
                ];
                assert_eq!([ix, iz], hole, "{eye}: ring {k}'s hole");
                assert_eq!(inner_step * cells as f32, step * (cells / 2) as f32);
            }
        }
    }

    #[test]
    fn the_vertices_drawn_count_the_lattice_points_once() {
        assert_eq!(vertices_drawn(1, 16), 17 * 17 + 64);
        assert_eq!(vertices_drawn(4, 16), 17 * 17 + 3 * (17 * 17 - 7 * 7) + 64);
        // The desktops' 7 rings of 64: about 24,000.
        assert_eq!(vertices_drawn(7, 64), 4225 + 6 * (4225 - 961) + 256);
    }
}
