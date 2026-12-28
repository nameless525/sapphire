//! A zone's walkable polygons as plain data: what the cooker writes and the simulation reads.
//!
//! The cooker must never link the simulation, and the simulation must never link a baker (the lesson
//! of #74), so the format they agree on lives below them both, as `sapphire_colliders`' does.
//!
//! # Owns
//!
//! - **The cooked format:** [`NavMesh`], an rkyv archive (`.snav`), one flat polygon graph per zone.
//!   A tile is the cook's unit, not the runtime's: the simulation streams nothing, so a zone's tiles
//!   are one graph before its first step, and a seam is an ordinary shared edge by then.
//! - **Its checks:** [`ArchivedNavMesh::validate`], whatever wrote the bytes.
//!
//! # Does not own
//!
//! - Baking and stitching: `sapphire_pipeline`'s `nav` module, on `rerecast`.
//! - Point location and paths: `sapphire_nav`.
//!
//! # Ground polygons (M6 W12c)
//!
//! A polygon a terrain's field gives is flagged as the ground's ([`NavMesh::ground`]): its corners say where it
//! is on the XZ plane, and its height anywhere is the field's, which `sapphire_nav` reads from a height source
//! the zone hands in. A polygon over rolling ground is wide, and its plane can stand metres off a valley's
//! floor; a collider's polygons keep their planes, so a bridge over terrain still tells its floor from the
//! ground's.
//!
//! # Determinism
//!
//! Vertices are whole cells, so nothing in the graph's shape is a float. A vertex's position is
//! `origin + cell × size`, in plain `+` and `*`, which every architecture rounds alike. Nothing here
//! depends on hash order or addresses.

use bevy_reflect::TypePath;
use sapphire_reflect::Versioned;
use sapphire_serialize::CookedError;
use sapphire_serialize::cooked::AlignedVec;

/// Conventional file extension for cooked navigation meshes.
pub const NAVMESH_EXTENSION: &str = "snav";

/// In [`NavMesh::neighbours`]: nothing walkable lies across this edge.
pub const NO_NEIGHBOUR: u32 = u32::MAX;

/// Most corners one polygon may have: `rerecast`'s six, plus what a seam can add along an edge.
pub const MAX_CORNERS: usize = 32;

/// A zone's polygon graph. See the [crate docs](self).
///
/// Corners wind so that `cross(b − a, c − a)` on the XZ plane, written `(b.z − a.z) × (c.x − a.x) −
/// (b.x − a.x) × (c.z − a.z)`, isn't negative for any three in order. A seam can leave three in a line.
#[derive(Clone, Debug, Default, PartialEq, TypePath, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
#[type_path = "sapphire::navmesh"]
pub struct NavMesh {
    /// Where cell `[0, 0, 0]` is, in metres.
    pub origin: [f32; 3],
    /// A cell's side on the XZ plane, in metres.
    pub cell_size: f32,
    /// A cell's height, in metres.
    pub cell_height: f32,
    /// Vertices, in whole cells from [`Self::origin`].
    pub vertices: Vec<[i32; 3]>,
    /// Where each polygon's corners start in [`Self::corners`], with one more entry at the end.
    pub polygon_starts: Vec<u32>,
    /// A polygon's corners, as indices into [`Self::vertices`].
    pub corners: Vec<u32>,
    /// Beside [`Self::corners`]: the polygon across the edge from this corner to the next, or
    /// [`NO_NEIGHBOUR`].
    pub neighbours: Vec<u32>,
    /// Which polygons are the ground's, a bit each (polygon `p` is bit `p % 32` of word `p / 32`), whose
    /// height is a terrain's rather than their plane's ([crate docs](self)); empty when none is.
    pub ground: Vec<u32>,
}

impl Versioned for NavMesh {
    /// 1: M3 P0. 2: M6 W12c, [`NavMesh::ground`]; every navmesh moves by the version alone.
    const VERSION: u32 = 2;
}

/// Whether polygon `polygon`'s bit is set in a [`NavMesh::ground`] list of `words`.
fn ground_bit(words: impl Fn(usize) -> Option<u32>, polygon: usize) -> bool {
    words(polygon / 32).is_some_and(|word| word >> (polygon % 32) & 1 == 1)
}

/// Cooked bytes that can't be walked.
#[derive(Debug, thiserror::Error)]
pub enum NavMeshError {
    #[error(transparent)]
    Cooked(#[from] CookedError),
    #[error("cells of {size} by {height} m aren't usable")]
    Cells { size: f32, height: f32 },
    #[error("the origin isn't finite")]
    Origin,
    #[error("vertex {vertex} does not have a finite world position")]
    Position { vertex: usize },
    #[error("polygon {polygon}'s corners don't run in order inside the list")]
    Starts { polygon: usize },
    #[error("polygon {polygon} has {corners} corners, not 3 to {MAX_CORNERS}")]
    Corners { polygon: usize, corners: usize },
    #[error("polygon {polygon} names vertex {vertex}, of {vertices}")]
    Vertex { polygon: usize, vertex: u32, vertices: usize },
    #[error("polygon {polygon} winds the wrong way, or isn't convex")]
    Winding { polygon: usize },
    #[error("polygon {polygon} names neighbour {neighbour}, of {polygons}")]
    Neighbour { polygon: usize, neighbour: u32, polygons: usize },
    #[error("polygon {polygon} names {neighbour} across an edge {neighbour} doesn't share back")]
    OneWay { polygon: usize, neighbour: u32 },
    #[error("{corners} corners with {neighbours} neighbours")]
    Lengths { corners: usize, neighbours: usize },
    #[error("{words} words of ground bits for {polygons} polygons: none, or a bit a polygon and no more")]
    Ground { words: usize, polygons: usize },
    /// A navmesh baked over terrain, given without the terrain's heights (M6 W12c): its ground polygons would
    /// stand on their planes, which leave the ground by metres. What a simulation's `set_navigation` says of a
    /// navmesh given alone, and `ZoneGround::from_cooked` of one in a zone without terrain; the load of the zone
    /// baked over that terrain hands the heights in.
    #[error(
        "{ground} of its polygons are a terrain's ground and it has no height source: only the zone baked over \
         that terrain hands its heights in, so load it with that zone"
    )]
    GroundHeights { ground: usize },
}

impl NavMesh {
    pub fn to_cooked(&self) -> Result<AlignedVec, NavMeshError> {
        Ok(sapphire_serialize::to_cooked(self)?)
    }

    /// Reads cooked bytes in place, checking the envelope, the archive and the graph
    /// ([`ArchivedNavMesh::validate`]).
    pub fn read(bytes: &[u8]) -> Result<&ArchivedNavMesh, NavMeshError> {
        let mesh = sapphire_serialize::access::<Self>(bytes)?;
        mesh.validate()?;
        Ok(mesh)
    }

    /// How many polygons there are.
    pub fn polygon_count(&self) -> usize {
        self.polygon_starts.len().saturating_sub(1)
    }

    /// Whether polygon `polygon` is the ground's ([`Self::ground`]).
    pub fn is_ground(&self, polygon: usize) -> bool {
        ground_bit(|word| self.ground.get(word).copied(), polygon)
    }

    /// Flags polygon `polygon` as the ground's, or not, growing [`Self::ground`] to hold every polygon's bit
    /// the first time one is.
    pub fn set_ground(&mut self, polygon: usize, ground: bool) {
        if !ground && self.ground.is_empty() {
            return;
        }
        let words = self.polygon_count().max(polygon + 1).div_ceil(32);
        if self.ground.len() < words {
            self.ground.resize(words, 0);
        }
        let bit = 1 << (polygon % 32);
        if ground {
            self.ground[polygon / 32] |= bit;
        } else {
            self.ground[polygon / 32] &= !bit;
        }
    }
}

impl ArchivedNavMesh {
    /// How many polygons there are.
    pub fn polygon_count(&self) -> usize {
        self.polygon_starts.len().saturating_sub(1)
    }

    /// Whether polygon `polygon` is the ground's ([`NavMesh::ground`]).
    pub fn is_ground(&self, polygon: usize) -> bool {
        ground_bit(|word| self.ground.get(word).map(|word| word.to_native()), polygon)
    }

    /// Where cell `[0, 0, 0]` is, in metres.
    pub fn origin(&self) -> [f32; 3] {
        self.origin.map(|v| v.to_native())
    }

    /// A vertex, in whole cells.
    pub fn vertex(&self, index: usize) -> [i32; 3] {
        self.vertices[index].map(|v| v.to_native())
    }

    /// The range of a polygon's corners in the corner lists.
    pub fn corner_range(&self, polygon: usize) -> std::ops::Range<usize> {
        self.polygon_starts[polygon].to_native() as usize
            ..self.polygon_starts[polygon + 1].to_native() as usize
    }

    /// Checks everything the runtime relies on, whatever wrote these bytes: every index in range,
    /// every polygon convex and wound one way, and every shared edge shared from both sides.
    pub fn validate(&self) -> Result<(), NavMeshError> {
        let (size, height) = (self.cell_size.to_native(), self.cell_height.to_native());
        if !(size.is_finite() && height.is_finite() && size > 0.0 && height > 0.0) {
            return Err(NavMeshError::Cells { size, height });
        }
        if !self.origin().iter().all(|v| v.is_finite()) {
            return Err(NavMeshError::Origin);
        }
        let origin = self.origin();
        for index in 0..self.vertices.len() {
            let cell = self.vertex(index);
            if !(0..3).all(|axis| {
                let scale = if axis == 1 { height } else { size };
                (origin[axis] + cell[axis] as f32 * scale).is_finite()
            }) {
                return Err(NavMeshError::Position { vertex: index });
            }
        }
        if self.corners.len() != self.neighbours.len() {
            return Err(NavMeshError::Lengths {
                corners: self.corners.len(),
                neighbours: self.neighbours.len(),
            });
        }
        let polygons = self.polygon_count();
        let words = self.ground.len();
        let past = self.ground.last().map_or(0, |word| {
            let used = polygons % 32;
            if used == 0 { 0 } else { word.to_native() >> used }
        });
        if words != 0 && (words != polygons.div_ceil(32) || past != 0) {
            return Err(NavMeshError::Ground { words, polygons });
        }
        let mut previous_end = 0;
        for polygon in 0..polygons {
            let start = self.polygon_starts[polygon].to_native() as usize;
            let end = self.polygon_starts[polygon + 1].to_native() as usize;
            if start != previous_end || end < start || end > self.corners.len() {
                return Err(NavMeshError::Starts { polygon });
            }
            previous_end = end;
            let corners = end - start;
            if !(3..=MAX_CORNERS).contains(&corners) {
                return Err(NavMeshError::Corners { polygon, corners });
            }
            for corner in &self.corners[start..end] {
                let vertex = corner.to_native();
                if vertex as usize >= self.vertices.len() {
                    return Err(NavMeshError::Vertex { polygon, vertex, vertices: self.vertices.len() });
                }
            }
            if !winds_right(corners, |i| self.vertex(self.corners[start + i].to_native() as usize)) {
                return Err(NavMeshError::Winding { polygon });
            }
        }
        if previous_end != self.corners.len()
            || self.polygon_starts.first().is_some_and(|v| v.to_native() != 0)
        {
            return Err(NavMeshError::Starts { polygon: polygons });
        }
        for polygon in 0..polygons {
            for corner in self.corner_range(polygon) {
                let neighbour = self.neighbours[corner].to_native();
                if neighbour == NO_NEIGHBOUR {
                    continue;
                }
                if neighbour as usize >= polygons {
                    return Err(NavMeshError::Neighbour { polygon, neighbour, polygons });
                }
                let range = self.corner_range(polygon);
                let next = if corner + 1 == range.end { range.start } else { corner + 1 };
                let a = self.vertex(self.corners[corner].to_native() as usize);
                let b = self.vertex(self.corners[next].to_native() as usize);
                // A baked step can have different heights on the two sides. Its projected edge
                // still agrees exactly; climb acceptance belongs to the baker.
                let projected = |v: [i32; 3]| [v[0], v[2]];
                let other_range = self.corner_range(neighbour as usize);
                let back = neighbour as usize != polygon
                    && other_range.clone().any(|other| {
                        let next = if other + 1 == other_range.end { other_range.start } else { other + 1 };
                        self.neighbours[other].to_native() == polygon as u32
                            && projected(self.vertex(self.corners[other].to_native() as usize))
                                == projected(b)
                            && projected(self.vertex(self.corners[next].to_native() as usize)) == projected(a)
                    });
                if !back {
                    return Err(NavMeshError::OneWay { polygon, neighbour });
                }
            }
        }
        Ok(())
    }
}

/// Whether a polygon is convex and winds as [`NavMesh`] requires. Shared with the tile baker
/// so it can retry a bad contour before stitching. `at` reads corners in order, from zero.
/// A straight side may contain seam cuts, but a whole polygon cannot lie on one line.
pub fn winds_right(corners: usize, at: impl Fn(usize) -> [i32; 3]) -> bool {
    if !(3..=MAX_CORNERS).contains(&corners) {
        return false;
    }
    let cross = |a: [i32; 3], b: [i32; 3], c: [i32; 3]| {
        let dx = i128::from(b[0]) - i128::from(a[0]);
        let dz = i128::from(b[2]) - i128::from(a[2]);
        dz * (i128::from(c[0]) - i128::from(a[0])) - dx * (i128::from(c[2]) - i128::from(a[2]))
    };
    let mut area = 0i128;
    for i in 0..corners {
        let (a, b) = (at(i), at((i + 1) % corners));
        // Distinct projected corners rule out zero edges and polygons that walk an outline
        // more than once. Checking every corner against every edge also rejects star polygons
        // whose consecutive turns alone can all have the expected sign.
        for j in 0..corners {
            let c = at(j);
            if (j != i && a[0] == c[0] && a[2] == c[2]) || cross(a, b, c) < 0 {
                return false;
            }
        }
        area += cross(at(0), a, b);
    }
    area > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two unit squares side by side, sharing the edge at x = 1.
    fn two_squares() -> NavMesh {
        NavMesh {
            origin: [0.0, 0.0, 0.0],
            cell_size: 1.0,
            cell_height: 1.0,
            vertices: vec![[0, 0, 0], [0, 0, 1], [1, 0, 1], [1, 0, 0], [2, 0, 1], [2, 0, 0]],
            polygon_starts: vec![0, 4, 8],
            corners: vec![0, 1, 2, 3, 3, 2, 4, 5],
            neighbours: vec![
                NO_NEIGHBOUR,
                NO_NEIGHBOUR,
                1,
                NO_NEIGHBOUR,
                0,
                NO_NEIGHBOUR,
                NO_NEIGHBOUR,
                NO_NEIGHBOUR,
            ],
            ground: Vec::new(),
        }
    }

    #[test]
    fn a_neighbour_must_share_this_edge_and_cannot_be_itself() {
        for self_link in [false, true] {
            let mut mesh = two_squares();
            if self_link {
                mesh.neighbours[2] = 0;
            } else {
                mesh.neighbours[4] = NO_NEIGHBOUR;
                mesh.neighbours[5] = 0;
            }
            assert!(matches!(
                NavMesh::read(&mesh.to_cooked().expect("write")),
                Err(NavMeshError::OneWay { .. })
            ));
        }
    }

    #[test]
    fn shared_edges_agree_in_projection_even_across_a_step() {
        let mut mesh = two_squares();
        mesh.vertices.extend([[1, 1, 0], [1, 1, 1]]);
        mesh.corners[4] = 6;
        mesh.corners[5] = 7;
        assert!(NavMesh::read(&mesh.to_cooked().expect("write")).is_ok());
        mesh.vertices[6][0] += 9;
        mesh.vertices[7][0] += 9;
        mesh.vertices[4][0] += 9;
        mesh.vertices[5][0] += 9;
        assert!(matches!(NavMesh::read(&mesh.to_cooked().expect("write")), Err(NavMeshError::OneWay { .. })));
    }

    #[test]
    fn ground_bits_are_none_or_one_a_polygon() {
        let mut mesh = two_squares();
        assert!(!NavMesh::read(&mesh.to_cooked().expect("write")).expect("reads").is_ground(1));
        mesh.set_ground(1, true);
        assert_eq!(mesh.ground, [0b10]);
        let cooked = mesh.to_cooked().expect("write");
        let read = NavMesh::read(&cooked).expect("reads");
        assert!(!read.is_ground(0) && read.is_ground(1));
        mesh.set_ground(1, false);
        assert_eq!(mesh.ground, [0]);
        for ground in [vec![0b100], vec![0, 0]] {
            let mesh = NavMesh { ground, ..two_squares() };
            assert!(matches!(
                NavMesh::read(&mesh.to_cooked().expect("write")),
                Err(NavMeshError::Ground { .. })
            ));
        }
    }

    #[test]
    fn polygons_need_a_distinct_convex_outline_with_area() {
        for vertices in [
            vec![[0, 0, 0], [0, 0, 0], [0, 0, 0]],
            vec![[0, 0, 0], [1, 0, 0], [2, 0, 0]],
            vec![[0, 0, 0], [1, 0, 1], [0, 0, 1], [1, 0, 0]],
            vec![[0, 0, 0], [0, 0, 1], [1, 0, 1], [0, 0, 0], [1, 0, 0]],
        ] {
            let count = vertices.len() as u32;
            let mesh = NavMesh {
                vertices,
                cell_size: 1.0,
                cell_height: 1.0,
                polygon_starts: vec![0, count],
                corners: (0..count).collect(),
                neighbours: vec![NO_NEIGHBOUR; count as usize],
                ..NavMesh::default()
            };
            assert!(matches!(
                NavMesh::read(&mesh.to_cooked().expect("write")),
                Err(NavMeshError::Winding { .. })
            ));
        }
        // A seam may split a straight edge without making the polygon degenerate.
        let mut mesh = two_squares();
        mesh.neighbours.fill(NO_NEIGHBOUR);
        mesh.polygon_starts = vec![0, 5];
        mesh.vertices = vec![[0, 0, 0], [0, 0, 1], [0, 0, 2], [1, 0, 2], [1, 0, 0]];
        mesh.corners = vec![0, 1, 2, 3, 4];
        mesh.neighbours.truncate(5);
        assert!(NavMesh::read(&mesh.to_cooked().expect("write")).is_ok());
    }

    #[test]
    fn exact_cell_orientation_widens_before_subtracting() {
        let mut mesh = two_squares();
        mesh.vertices = vec![
            [i32::MIN, 0, i32::MIN],
            [i32::MIN, 0, i32::MAX],
            [i32::MAX, 0, i32::MAX],
            [i32::MAX, 0, i32::MIN],
        ];
        mesh.cell_size = 1e-8;
        mesh.polygon_starts = vec![0, 4];
        mesh.corners = vec![0, 1, 2, 3];
        mesh.neighbours = vec![NO_NEIGHBOUR; 4];
        assert!(NavMesh::read(&mesh.to_cooked().expect("write")).is_ok());
        mesh.cell_size = f32::MAX;
        assert!(matches!(
            NavMesh::read(&mesh.to_cooked().expect("write")),
            Err(NavMeshError::Position { .. })
        ));
    }

    #[test]
    fn a_cooked_mesh_reads_back_in_place() {
        let bytes = two_squares().to_cooked().expect("write");
        let read = NavMesh::read(&bytes).expect("read");
        assert_eq!(read.polygon_count(), 2);
        assert_eq!(read.vertex(4), [2, 0, 1]);
        assert_eq!(read.corner_range(1), 4..8);
    }

    /// Whatever wrote these, `read` must refuse them: a pack's bytes needn't come from our cooker.
    #[test]
    fn cooked_data_the_runtime_cant_walk_is_refused() {
        type Tamper = fn(&mut NavMesh);
        let cases: [(&str, &str, Tamper); 7] = [
            ("cell", "cells", |mesh| mesh.cell_size = 0.0),
            ("origin", "origin", |mesh| mesh.origin[1] = f32::NAN),
            ("starts", "in order", |mesh| mesh.polygon_starts[1] = 9),
            ("vertex", "names vertex", |mesh| mesh.corners[0] = 99),
            ("winding", "winds", |mesh| mesh.corners[..4].reverse()),
            ("neighbour", "names neighbour", |mesh| mesh.neighbours[2] = 7),
            ("one way", "doesn't share", |mesh| mesh.neighbours[4] = NO_NEIGHBOUR),
        ];
        for (what, expected, tamper) in cases {
            let mut tampered = two_squares();
            tamper(&mut tampered);
            let bytes = tampered.to_cooked().expect("write");
            let message = NavMesh::read(&bytes).expect_err(what).to_string();
            assert!(message.contains(expected), "{what}: `{message}` must say `{expected}`");
        }
    }

    #[test]
    fn the_winding_the_docs_name_is_the_one_checked() {
        let mesh = two_squares();
        let bytes = mesh.to_cooked().expect("write");
        assert!(NavMesh::read(&bytes).is_ok(), "the test's squares wind as documented");
    }
}
