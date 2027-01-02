//! Presentation contact for the heroine's long hair and deforming shirt.
//!
//! # Other people
//!
//! Whoever her springs are told of ([`SpringBones::set_others`](super::SpringBones::set_others)) is measured as her own arms are
//! (M7 R1), and nobody near changes nothing to the bit. Three things are theirs alone:
//!
//! - **The way out.** Her arms hang where the search's six ways round lead out of them. Somebody's chest may be anywhere. So a
//!   strand whose best turn is still in them is turned straight out, and then by small turns all round, and pays nothing for
//!   leaving its route ([`choose`]).
//! - **Before its tick.** Who reels or comes up moves a few centimetres in the four or eight ticks that a light tier has between
//!   a strand's solves. So in each frame that has room for it the strand they've come deepest into solves, by as much as that
//!   frame may turn it ([`Clearance::sooner`]).
//! - **Past them.** A strand that's wedged between somebody and her shirt has room only on their other side, where no small turn
//!   leads. It looks for that a few turns at a time and then goes there through them ([`Lay::look_past`]).
//!
//! Once they let go she's told of nobody, and her hair goes back into them, as her springs' does.

mod others;
mod profile;
mod residual;
mod underarm;

use std::f32::consts::TAU;

use others::{Around, Shapes};
pub use profile::ClearanceProfile;
use residual::{Residual, short_face::LOCKS, short_face::ShortFace};
use sapphire_assets::mesh::Mesh;
use sapphire_assets::rig::{ArchivedCharacterRig, ArchivedColliderShape, ArchivedSpringTip, HumanBone};
use sapphire_assets::skeleton::ArchivedSkeleton;
use sapphire_math::{Affine3A, Quat, Vec3};
use underarm::Underarm;

use super::others::Outside;
use super::{
    CharacterPose, ClearanceMeasures, ClearanceSchedule, ClearanceSearch, Frame, Placed, SpringEntry,
};
use crate::Bind;

const CELL: f32 = 0.01;
const GRID: usize = 128;
const HALF: f32 = GRID as f32 * CELL * 0.5;
const GARMENT_MARGIN: f32 = 0.012;
const RELEASE_HALF_LIFE: f32 = 4.0; // Presentation ticks.
const CLEAR: f32 = 0.0008;
const MAX_TURN_PER_TICK: f32 = 4.5;
/// The most a strand turns from what it held in one solve across a cut, and in one in an entry's window
/// ([`Since::Window`]), in degrees.
const CUT_TURN: f32 = 28.0;

/// What a strand's solve takes as having passed since it last solved ([`choose`]).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Since {
    /// A cut: no time, and a search of every turn up to [`CUT_TURN`].
    Cut,
    /// Its ticks, turning at most [`MAX_TURN_PER_TICK`] a tick.
    Ticks(f32),
    /// Its ticks since an entry, in the entry's window ([`Clearance::lying_in`]): a steady solve's search, at a
    /// cut's reach, none on the entry's own frame.
    Window(f32),
}
const LOOKAHEAD_TICKS: f32 = 2.0;
/// A solve this long after the last says nothing of the motion now, so it forecasts none.
const FORECAST_TICKS: f32 = 4.0;
/// A solve's parts, in the order a frame takes them ([`Clearance::parts`]): the garment posed, its
/// envelope's three axes, the forecast envelope's three, then each strand, the residual and the face's
/// locks.
const POSE: usize = 0;
const AXES: usize = 1;
const AHEAD_AXES: usize = 4;
const STRANDS: usize = 7;
/// The ticks a reset entry's chain takes on the phones ([`SpringEntry::Chain`], M6 J1b): the entry's own,
/// so no strand lies through the shirt on the entry's frame.
const CHAIN_TICKS: u32 = 1;
/// The ticks [`ClearanceSchedule::SplitChain`]'s chain takes: the entry's and the next, about halving the
/// entry's frame on Mobile-Low. Alone, a strand on the second tick lay as the animation put it on the cut's
/// drawn frame (`cutin-phone`: 65,991 pixels, the hair through the shirt down the heroine's back, M6 J1b),
/// so the entry's window turns those lying in out on the first (M6 J1c, [`Clearance::lying_in`]).
const SPLIT_CHAIN_TICKS: u32 = 2;

/// What each part of a solve costs, in µs: what [`Spread`] balances, by their ratios.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Costs {
    /// Posing the garment, mostly the underarm's relief.
    pose: u32,
    axis: u32,
    /// An axis of the forecast envelope, which forecasts only under 4 ticks.
    ahead_axis: u32,
    strand: u32,
    residual: u32,
    /// A face lock, with its share of the face's field.
    lock: u32,
}

impl Costs {
    /// H5's probe of the walk on Desktop-Low (release, on the M5), which J1 spread by
    /// ([`ClearanceSchedule::J1`]): M4 H7 made most parts cheaper but left these as they were, since which
    /// tick a part falls on decides what it reads.
    const H5: Self = Self { pose: 212, axis: 111, ahead_axis: 105, strand: 6, residual: 303, lock: 131 };
    /// The district fight's walk on Desktop-Low traced part by part (M6 J1b, release, on the M5 at a load
    /// of about 6): posing 87, an axis 87 where the strands read it in the same update and 143 rastered
    /// whole, a strand 24 on average (2 to 71: most of it the strands lying on the shirt), the residual
    /// 196 and a face lock 160. H5's had the strands at a quarter of this and the locks at less than
    /// their share, so a tick with every strand on it, or every lock, read 0.45 to 0.49 ms against
    /// Desktop-Low's 0.5.
    const MEASURED: Self =
        Self { pose: 87, axis: 110, ahead_axis: 110, strand: 24, residual: 196, lock: 160 };
    /// The same walk's parts in their first solve after a cut (M6 J1b): a strand searches every turn it
    /// may take, so one lying on the shirt costs 300 to 520 and the twelve 196 each on average; the
    /// residual (73) and the face's locks (2) have no history to carry, and the forecast envelope isn't
    /// posed, so its axes cost nothing.
    const ACROSS_A_CUT: Self =
        Self { pose: 87, axis: 110, ahead_axis: 0, strand: 196, residual: 73, lock: 2 };
}
/// A part's pending ticks start here at a cut ([`Clearance::enter`]): from here on it has not solved since
/// one, so its next solve takes no time as having passed, as across a cut, while the ticks it has waited
/// still count past it (M6 J1).
const CUT: f64 = 1e9;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Influence {
    joint: usize,
    local: Vec3,
    weight: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Point {
    parts: [Influence; 4],
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct MorphPoint {
    shirt_point: usize,
    target: usize,
    joint_offsets: [Vec3; 4],
}

impl Point {
    fn model(self, pose: &[Affine3A]) -> Vec3 {
        self.parts
            .iter()
            .filter(|p| p.weight > 0.0)
            .fold(Vec3::ZERO, |sum, p| sum + pose[p.joint].transform_point3(p.local) * p.weight)
    }

    /// Split skinning into the part rotated by the root and the part staying put.
    fn split(self, pose: &[Affine3A], chest_from_model: Affine3A, root: Vec3, joints: &[usize]) -> Probe {
        let mut probe = Probe::default();
        for p in self.parts.iter().filter(|p| p.weight > 0.0) {
            let point = chest_from_model.transform_point3(pose[p.joint].transform_point3(p.local));
            if joints.contains(&p.joint) {
                probe.rotating += (point - root) * p.weight;
                probe.fixed += root * p.weight;
            } else {
                probe.fixed += point * p.weight;
            }
        }
        probe
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Probe {
    fixed: Vec3,
    rotating: Vec3,
    radius: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Limb {
    joint: usize,
    offset: Vec3,
    tail: Vec3,
    radius: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Relief {
    direction: Vec3,
    rotation: Quat,
}

impl Relief {
    fn rotation(along: Vec3, direction: Vec3, degrees: f32) -> Quat {
        along
            .cross(direction)
            .try_normalize()
            .map_or(Quat::IDENTITY, |axis| Quat::from_axis_angle(axis, degrees.to_radians()))
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Strand {
    joints: Vec<usize>,
    /// Where its tail stands in its last joint's space when a mobile skeleton cut dropped the tail joint
    /// (M6 C8, `SpringTip::Point`): the strand ends there, as it ended at that joint.
    tip: Option<Vec3>,
    samples: Vec<Point>,
    side: f32,
    front: f32,
    shoulder_route: Option<usize>,
    relief: Relief,
    /// What it held before an entry's window turned it out of the garment ([`Clearance::lying_in`]), while
    /// it hasn't solved since the cut: its solve across the cut starts from here, so it lands where a whole
    /// solve across the cut would (M6 J1c).
    before_window: Option<Relief>,
    previous_probes: Vec<Probe>,
    /// How it lay in others as it last solved ([`Clearance::sooner`]).
    lay: Lay,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Interval {
    lo: f32,
    hi: f32,
}

impl Interval {
    const EMPTY: Self = Self { lo: f32::INFINITY, hi: f32::NEG_INFINITY };

    fn add(&mut self, v: f32) {
        self.lo = self.lo.min(v);
        self.hi = self.hi.max(v);
    }
}

/// Inclusive bounds on all three grids. The clamped cell index is monotone, so
/// taking the bounds of the projected vertices gives the same cells as projecting
/// the triangle's bounds. Keep the original points for barycentric interpolation.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Cells {
    low: [u8; 3],
    high: [u8; 3],
}

impl Cells {
    const EMPTY: Self = Self { low: [u8::MAX; 3], high: [0; 3] };

    fn union(self, other: Self) -> Self {
        Self {
            low: std::array::from_fn(|i| self.low[i].min(other.low[i])),
            high: std::array::from_fn(|i| self.high[i].max(other.high[i])),
        }
    }

    fn span(self, axis: usize) -> (usize, usize) {
        (usize::from(self.low[axis]), usize::from(self.high[axis]))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ProjectedFace {
    indices: [u32; 3],
    cells: Cells,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ProjectedVertex {
    point: Vec3,
    cell: [u8; 3],
}

/// Orthographic depth ranges along the chest's local axes. A point must lie inside all
/// three projections to belong to the garment envelope.
///
/// An axis's cells are kept by tiles, each valid only for the current garment pose. Where the
/// strands read an axis in the same update it refits in, it rasters as it refits the tiles read since
/// it last did, and any other when one of its cells is first read, from the triangles whose bounds
/// reach it, so only the tiles read are rastered. Where they read it on a later tick of the interval,
/// it rasters every triangle at once as it refits, so the work stays on the axis's own tick. A cell's
/// range is the least and greatest depth its triangles give, which no order changes, so either way it
/// comes out as a raster of the whole grid would leave it.
#[derive(Clone, Debug, PartialEq)]
struct Garment {
    /// The garment's triangles, in the order of `nodes`' leaves.
    triangles: Vec<ProjectedFace>,
    /// A tree over `triangles`, grouped as they lie at rest: each node's left child follows it.
    nodes: Vec<Node>,
    /// Per node, the cell bounds of its triangles where the garment was last posed.
    bounds: Vec<Cells>,
    /// Where the garment was last posed, which its axes raster.
    vertices: Vec<ProjectedVertex>,
    /// Per axis, each cell's depth range.
    grids: [Vec<Interval>; 3],
    /// One bit per tile in each row. The first mask tracks tiles rastered for this pose,
    /// the second those read by the strands and worth rastering on the next refit.
    tiles: [[u16; TILES]; 3],
    read: [[u16; TILES]; 3],
    /// Per axis, whether the garment has posed since it last refit ([`ClearanceMeasures::stale_reads`]).
    posed: [bool; 3],
    min: Vec3,
    max: Vec3,
}

/// A tree of triangles split down the widest axis of their rest centers.
/// Children follow their parent, the left child immediately after it. Only leaves
/// need a range of entries, up to the leaf size chosen for each tree.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Node {
    Branch { right: usize },
    Leaf { start: usize, len: u8 },
}

impl Node {
    fn layout<T, K: Ord>(
        items: &mut [T],
        start: usize,
        nodes: &mut Vec<Self>,
        leaf_size: u8,
        key: impl Fn(&T) -> (Vec3, K) + Copy,
    ) {
        debug_assert!(leaf_size > 0);
        if items.len() <= usize::from(leaf_size) {
            nodes.push(Self::Leaf { start, len: items.len() as u8 });
            return;
        }
        let (lo, hi) = items.iter().fold(
            (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
            |(lo, hi), item| {
                let center = key(item).0;
                (lo.min(center), hi.max(center))
            },
        );
        let extent = hi - lo;
        let axis = if extent.x >= extent.y && extent.x >= extent.z {
            0
        } else if extent.y >= extent.z {
            1
        } else {
            2
        };
        items.sort_unstable_by(|a, b| {
            let (a, b) = (key(a), key(b));
            a.0[axis].total_cmp(&b.0[axis]).then(a.1.cmp(&b.1))
        });
        let at = nodes.len();
        nodes.push(Self::Branch { right: 0 });
        let (left, right) = items.split_at_mut(items.len() / 2);
        Self::layout(left, start, nodes, leaf_size, key);
        nodes[at] = Self::Branch { right: nodes.len() };
        Self::layout(right, start + left.len(), nodes, leaf_size, key);
    }
}

/// The side of a tile of a garment's grid, in cells, which rasters as one.
const TILE: usize = 8;
const TILES: usize = GRID / TILE;
const _: () = assert!(GRID.is_multiple_of(TILE) && TILES <= u16::BITS as usize);
const _: () = assert!(GRID - 1 <= u8::MAX as usize);

/// The cell along a grid's axis that `x` falls in, clamped to the grid.
fn cell_index(x: f32) -> usize {
    // The unsigned cast truncates positive values and saturates negative ones to zero.
    (((x + HALF) / CELL) as u32).min(GRID as u32 - 1) as usize
}

/// The centres of the grid cells, padded for a four-wide load at the last column.
/// Only lanes within the triangle's clipped bounds can write to the grid.
static CENTRES: [f32; GRID + 3] = {
    let mut centres = [0.0; GRID + 3];
    let mut i = 0;
    while i < centres.len() {
        centres[i] = (i as f32 + 0.5) * CELL - HALF;
        i += 1;
    }
    centres
};

/// Adds to `grid`, across `axis`, the triangle's depth at the centre of each cell of `cells`
/// (its columns, then its rows, inclusive) that it covers.
#[inline(always)]
fn cover(
    grid: &mut [Interval],
    axis: usize,
    triangle: [Vec3; 3],
    (xs, ys): ((usize, usize), (usize, usize)),
) {
    use sapphire_math::{Vec4, glam::Vec3Swizzles};
    // Put column, row and depth in x, y and z once per triangle.
    let [a, b, c] = match axis {
        0 => triangle.map(Vec3Swizzles::yzx),
        1 => triangle.map(Vec3Swizzles::zxy),
        _ => triangle,
    };
    let ab = b - a;
    let ac = c - a;
    let area = ab.x * ac.y - ab.y * ac.x;
    if area.abs() < 1.0e-9 {
        return;
    }
    let inverse = area.recip();
    // Test adjacent cells in groups of four, preserving the scalar operation order.
    let rows = &CENTRES[ys.0..=ys.1];
    for x in (xs.0..xs.1 + 1).step_by(4) {
        let dx = Vec4::from_slice(&CENTRES[x..]) - a.x;
        let sx = dx * ac.y;
        let tx = dx * ab.y;
        let lanes = (1u32 << (xs.1 - x + 1).min(4)) - 1;
        for (row, &centre) in rows.iter().enumerate() {
            let dy = centre - a.y;
            let s = (sx - dy * ac.x) * inverse;
            let t = (ab.x * dy - tx) * inverse;
            let inside = s.cmpge(Vec4::ZERO) & t.cmpge(Vec4::ZERO) & (s + t).cmple(Vec4::ONE);
            let mut covered = inside.bitmask() & lanes;
            if covered == 0 {
                continue;
            }
            let depths = a.z + s * ab.z + t * ac.z;
            let y = ys.0 + row;
            while covered != 0 {
                let lane = covered.trailing_zeros() as usize;
                grid[y * GRID + x + lane].add(depths[lane]);
                covered &= covered - 1;
            }
        }
    }
}

impl Garment {
    /// An envelope of `triangles`, grouped by where they lie on `rest`.
    fn new(rest: &[Vec3], triangles: &[[usize; 3]]) -> Self {
        let mut ordered: Vec<_> =
            triangles.iter().map(|&t| ((rest[t[0]] + rest[t[1]] + rest[t[2]]) / 3.0, t)).collect();
        let mut nodes = Vec::new();
        // A leaf can now reject faces by their cell bounds before fetching any vertices.
        Node::layout(&mut ordered, 0, &mut nodes, 32, |&item| item);
        // Keep the original eight-face ordering inside larger leaves too. This preserves
        // the order in which equal depths (including signed zeros) reach a cell.
        let count = nodes.len();
        for i in 0..count {
            if let Node::Leaf { start, len } = nodes[i] {
                let leaf = &mut ordered[start..start + usize::from(len)];
                Node::layout(leaf, start, &mut nodes, 8, |&item| item);
                nodes.truncate(count);
            }
        }
        Self {
            triangles: ordered
                .into_iter()
                .map(|(_, t)| ProjectedFace {
                    // Each distinct mesh index contributes at most one garment vertex.
                    indices: t.map(|i| u32::try_from(i).expect("mesh indices fit u32")),
                    cells: Cells::EMPTY,
                })
                .collect(),
            bounds: vec![Cells::EMPTY; nodes.len()],
            nodes,
            vertices: vec![ProjectedVertex { point: Vec3::ZERO, cell: [0; 3] }; rest.len()],
            grids: std::array::from_fn(|_| vec![Interval::EMPTY; GRID * GRID]),
            tiles: [[0; TILES]; 3],
            read: [[0; TILES]; 3],
            posed: [false; 3],
            min: Vec3::ZERO,
            max: Vec3::ZERO,
        }
    }

    #[cfg(test)]
    fn refit(&mut self, vertices: &[Vec3]) {
        self.bound(vertices);
        for axis in 0..3 {
            self.refit_axis(axis, false);
        }
    }

    /// Poses the envelope at `vertices`, which its axes are then refit from, and bounds it.
    fn bound(&mut self, vertices: &[Vec3]) {
        self.bound_from(vertices.iter().copied());
    }

    fn bound_from(&mut self, vertices: impl ExactSizeIterator<Item = Vec3>) {
        // A change of interval can bring a starved strand due before an axis refits.
        // Its reads must raster the new pose, even on tiles ready for the previous one.
        self.posed = [true; 3];
        self.tiles = [[0; TILES]; 3];
        assert_eq!(self.vertices.len(), vertices.len());
        self.min = Vec3::splat(f32::INFINITY);
        self.max = Vec3::splat(f32::NEG_INFINITY);
        for (vertex, point) in self.vertices.iter_mut().zip(vertices) {
            self.min = self.min.min(point);
            self.max = self.max.max(point);
            *vertex = ProjectedVertex { point, cell: point.to_array().map(|v| cell_index(v) as u8) };
        }
        for face in &mut self.triangles {
            let [a, b, c] = face.indices.map(|i| self.vertices[i as usize].cell);
            face.cells = Cells {
                low: std::array::from_fn(|i| a[i].min(b[i]).min(c[i])),
                high: std::array::from_fn(|i| a[i].max(b[i]).max(c[i])),
            };
        }
        for (i, node) in self.nodes.iter().enumerate().rev() {
            self.bounds[i] = match *node {
                Node::Branch { right } => self.bounds[i + 1].union(self.bounds[right]),
                Node::Leaf { start, len } => self.triangles[start..start + usize::from(len)]
                    .iter()
                    .map(|f| f.cells)
                    .fold(Cells::EMPTY, Cells::union),
            };
        }
    }

    /// Reads before a cut or reload no longer predict which tiles a strand will need.
    fn forget_reads(&mut self) {
        self.read = [[0; TILES]; 3];
    }

    /// Refits `axis` to where the garment was last posed, rastering every tile the garment reaches if
    /// `whole`, or else the tiles read since it last refit: the others raster as they're read.
    fn refit_axis(&mut self, axis: usize, whole: bool) {
        self.posed[axis] = false;
        let reading = std::mem::take(&mut self.read[axis]);
        if whole {
            self.tiles[axis].fill(0);
            match axis {
                0 => self.raster_whole::<0>(),
                1 => self.raster_whole::<1>(),
                _ => self.raster_whole::<2>(),
            }
        } else {
            // Walk the tree once per rectangle. Extend each run down only while every
            // tile in it was read, so no holes are rastered or tiles visited twice.
            let mut pending = reading;
            for y in 0..TILES {
                while pending[y] != 0 {
                    let x = pending[y].trailing_zeros() as usize;
                    let width = (pending[y] >> x).trailing_ones();
                    let run = (u16::MAX >> (u16::BITS - width)) << x;
                    let mut end = y;
                    while end < TILES && pending[end] & run == run {
                        pending[end] &= !run;
                        end += 1;
                    }
                    self.raster(axis, (x, y), (x + width as usize, end));
                }
            }
            self.tiles[axis] = reading;
        }
    }

    /// Rasters across `axis` every tile the garment reaches, from every triangle at once: the tiles
    /// past it are rastered if they're read.
    fn raster_whole<const AXIS: usize>(&mut self) {
        let Self { triangles, vertices, grids, tiles, min, max, .. } = self;
        if vertices.is_empty() {
            return;
        }
        let (u, v) = ((AXIS + 1) % 3, (AXIS + 2) % 3);
        let xs = (cell_index(min[u]) / TILE, cell_index(max[u]) / TILE);
        let ys = (cell_index(min[v]) / TILE, cell_index(max[v]) / TILE);
        let grid = &mut grids[AXIS];
        for y in ys.0 * TILE..(ys.1 + 1) * TILE {
            grid[y * GRID + xs.0 * TILE..y * GRID + (xs.1 + 1) * TILE].fill(Interval::EMPTY);
        }
        for triangle in triangles.iter() {
            let cells = (triangle.cells.span(u), triangle.cells.span(v));
            cover(grid, AXIS, triangle.indices.map(|i| vertices[i as usize].point), cells);
        }
        let row = (xs.0..=xs.1).fold(0, |row, x| row | 1 << x);
        tiles[AXIS][ys.0..=ys.1].fill(row);
    }

    /// The depth range of cell `x`, `y` across `axis`, rastering its tile if needed for this pose.
    fn cell(&mut self, axis: usize, x: usize, y: usize) -> Interval {
        let (col, row) = (x / TILE, y / TILE);
        let bit = 1 << col;
        self.read[axis][row] |= bit;
        if self.tiles[axis][row] & bit == 0 {
            self.raster(axis, (col, row), (col + 1, row + 1));
            self.tiles[axis][row] |= bit;
        }
        self.grids[axis][y * GRID + x]
    }

    /// Rasters the rectangle of tiles from `(left, top)` inclusive to `(right, bottom)` exclusive.
    fn raster(&mut self, axis: usize, low: (usize, usize), high: (usize, usize)) {
        // Select the projection once for the whole rectangle. In particular, the
        // swizzle in cover is then fixed throughout the triangle loop.
        match axis {
            0 => self.raster_axis::<0>(low, high),
            1 => self.raster_axis::<1>(low, high),
            _ => self.raster_axis::<2>(low, high),
        }
    }

    fn raster_axis<const AXIS: usize>(
        &mut self,
        (left, top): (usize, usize),
        (right, bottom): (usize, usize),
    ) {
        let Self { triangles, nodes, bounds, vertices, grids, .. } = self;
        let grid = &mut grids[AXIS];
        let (x0, y0) = (left * TILE, top * TILE);
        let (x1, y1) = (right * TILE - 1, bottom * TILE - 1);
        for y in y0..=y1 {
            grid[y * GRID + x0..=y * GRID + x1].fill(Interval::EMPTY);
        }
        let u = (AXIS + 1) % 3;
        let v = (AXIS + 2) % 3;
        // The columns and rows of the rectangle that these bounds reach, if any.
        let reach = |face: Cells| {
            let (xs, ys) = (face.span(u), face.span(v));
            let x = (xs.0.max(x0), xs.1.min(x1));
            let y = (ys.0.max(y0), ys.1.min(y1));
            (x.0 <= x.1 && y.0 <= y.1).then_some((x, y))
        };
        let mut stack = [0; 64];
        let mut depth = 1;
        while depth > 0 {
            depth -= 1;
            let i = stack[depth];
            if reach(bounds[i]).is_none() {
                continue;
            }
            let range = match nodes[i] {
                Node::Branch { right } => {
                    stack[depth] = right;
                    stack[depth + 1] = i + 1;
                    depth += 2;
                    continue;
                }
                Node::Leaf { start, len } => start..start + usize::from(len),
            };
            for triangle in &triangles[range] {
                if let Some(cells) = reach(triangle.cells) {
                    cover(grid, AXIS, triangle.indices.map(|i| vertices[i as usize].point), cells);
                }
            }
        }
    }

    fn within(&self, point: Vec3, margin: f32) -> bool {
        let margin = Vec3::splat(margin);
        (self.min - point).cmple(margin).all() && (point - self.max).cmple(margin).all()
    }

    /// How deep `point`, a ball of `radius`, lies in the envelope, 0 outside: the least over the three axes.
    /// Counts in `measures` a read of an axis posed since it last refit.
    fn depth(&mut self, point: Vec3, radius: f32, measures: &mut ClearanceMeasures) -> f32 {
        if !self.within(point, GARMENT_MARGIN + radius) || point.abs().max_element() >= HALF - CELL {
            return 0.0;
        }
        let sample = (point + Vec3::splat(HALF)) / CELL - Vec3::splat(0.5);
        let mut depth = f32::INFINITY;
        for axis in 0..3 {
            measures.stale_reads += u32::from(self.posed[axis]);
            let u = (axis + 1) % 3;
            let v = (axis + 2) % 3;
            let x = sample[u] as usize;
            let y = sample[v] as usize;
            let fx = sample[u] - x as f32;
            let fy = sample[v] - y as f32;
            let at = |a: Interval| (point[axis] - a.lo).min(a.hi - point[axis]);
            // Fade the edge of the sampled silhouette over a cell so entry stays continuous.
            let interpolate = |a: f32, b: f32, weight: f32| a + (b - a) * weight;
            let mut at = |x: usize, y: usize| at(self.cell(axis, x, y)).clamp(-CELL * 2.0, 1.0);
            let top = interpolate(at(x, y), at(x + 1, y), fx);
            let bottom = interpolate(at(x, y + 1), at(x + 1, y + 1), fx);
            let distance = interpolate(top, bottom, fy);
            depth = depth.min(distance + GARMENT_MARGIN + radius);
            if depth <= 0.0 {
                return 0.0;
            }
        }
        depth
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Clearance {
    chest: usize,
    shirt: Vec<Point>,
    shirt_morphs: Vec<MorphPoint>,
    triangles: Vec<[usize; 3]>,
    limbs: Vec<Limb>,
    strands: Vec<Strand>,
    garment: Garment,
    ahead_garment: Garment,
    posed_shirt: Vec<Vec3>,
    previous_shirt: Vec<Vec3>,
    posed_limbs: Vec<Placed>,
    previous_limbs: Vec<Placed>,
    ahead_limbs: Vec<Placed>,
    probes: Vec<Probe>,
    ahead_probes: Vec<Probe>,
    has_history: bool,
    waking: bool,
    residual: Option<Residual>,
    short_face: Option<ShortFace>,
    underarm: Option<Underarm>,
    /// How far ahead, in multiples of its motion since the one before, the garment was last posed
    /// forecast: the strands' solves forecast their own probes as far.
    forecast: f32,
    /// Per part of a solve ([`Self::parts`]), the presented ticks drawn since it last solved, which it
    /// takes as its elapsed time when it next does: [`CUT`] and up since a cut it hasn't solved since, which
    /// it takes as no time at all, so it solves as across a cut ([`Self::enter`]).
    pending: Vec<f64>,
    /// Per part, the presented ticks drawn at an interval since it last solved or the last cut
    /// ([`Self::count_held`]): a part held two whole intervals is due whatever its tick ([`Self::due`]).
    held: Vec<f64>,
    /// The tick of the last update at an interval: `None` begins an interval at the next, or solves every
    /// part there after an entry settled by solving ([`Self::due`]).
    last: Option<i64>,
    /// The ticks it has held since [`Self::last`], past the far band, which its interval stands still for.
    paused: i64,
    /// The tick of its interval the next tick drawn is: the parts from here on haven't solved in it.
    phase: u32,
    /// The tick of its interval each part solves on.
    spread: Spread,
    /// What [`Self::spread`] was fitted for: its interval and schedule.
    fitted: Option<(u32, ClearanceSchedule)>,
    /// How it spreads a solve ([`Self::set_schedule`]).
    schedule: ClearanceSchedule,
    /// The spread of an interval begun with strands that haven't solved since a cut, at a cut's costs,
    /// which runs instead of [`Self::spread`] while `entering` (M6 J1b, [`Self::begin`]).
    entry_spread: Spread,
    entering: bool,
    /// An entry's spread not yet ordered by what its strands need ([`Self::deepest_first`]).
    ranking: bool,
    /// An entry's spread is [`ClearanceSchedule::SplitChain`]'s chain: on the entry's own tick, the entry's
    /// window takes the strands lying in that wait for the next (M6 J1c, [`Self::begin`]).
    shirt_first: bool,
    /// How it searches a strand's turns ([`Self::set_search`], M6 J1d).
    search: ClearanceSearch,
    /// What it has measured since it was last asked ([`Self::take_measures`]).
    measures: ClearanceMeasures,
    /// Per strand, its probes as this update built them, whole ([`Built`]).
    built: Vec<Built>,
    /// Per probe of the strand solving, the arms its turns can bring it within reach of, a bit each, and the
    /// same for its forecast probes ([`reach_masks`]).
    masks: Vec<u32>,
    ahead_masks: Vec<u32>,
    /// Everybody else, and per probe as above who of them it can come to, now and ahead.
    around: Around,
    who: Vec<u16>,
    ahead_who: Vec<u16>,
    /// The strand that solves before its tick in this update, a bit ([`Self::sooner`]).
    soon: u32,
}

/// A strand's probes as an update built them ([`strand_probes`]): an update builds each strand's once and
/// reads them for its ranking, its window and its solve alike, the pose standing through all three
/// (M6 J1d).
#[derive(Clone, Debug, Default, PartialEq)]
struct Built {
    probes: Vec<Probe>,
    /// Which way the strand runs, or `None` where it has no length.
    along: Option<Vec3>,
    /// Whether this update built them.
    fresh: bool,
}

/// Where a solve's parts fall in its interval, each on one tick, so that no tick carries much more than
/// its share of the solve. The parts that read what others solve keep their order over the interval, so
/// each sees what those before it solved in the same one; the free parts, which read only the pose, go
/// wherever is lightest. Deterministic: the same interval always spreads the same way, so a replay
/// solves each part on the same frames every run.
#[derive(Clone, Debug, PartialEq)]
struct Spread {
    interval: u32,
    /// Per part, the tick of the interval it solves on, from 0.
    ticks: Vec<u32>,
    /// Per tick of the interval, what its parts cost.
    loads: Vec<u32>,
}

impl Spread {
    fn new(parts: usize) -> Self {
        // Room for the longest interval a tier runs (the phones' 16 past `near`, M6 J1), and twice it for
        // an entry's ([`Clearance::begin`]), so fitting any allocates nothing once the fit is made.
        let mut loads = Vec::with_capacity(32);
        loads.push(0);
        Self { interval: 1, ticks: vec![0; parts], loads }
    }

    /// Spreads the parts over `interval` ticks by `cost`: the least load a tick must take for them all to
    /// fit, filling the ticks in turn with the `ordered` parts in their order, then each `free` part on
    /// the lightest tick. Every part is in one of the two.
    fn fit(&mut self, interval: u32, ordered: &[usize], free: &[usize], cost: impl Fn(usize) -> u32) {
        let interval = interval.max(1);
        self.interval = interval;
        self.loads.clear();
        self.loads.resize(interval as usize, 0);
        let fits = |capacity: u32, ticks: &mut [u32], loads: &mut [u32]| {
            loads.fill(0);
            let mut tick = 0;
            for &part in ordered {
                let cost = cost(part);
                if loads[tick] > 0 && loads[tick] + cost > capacity {
                    tick += 1;
                    if tick == loads.len() {
                        return false;
                    }
                }
                loads[tick] += cost;
                ticks[part] = tick as u32;
            }
            for &part in free {
                let (tick, &load) =
                    loads.iter().enumerate().min_by_key(|&(_, &load)| load).expect("an interval has a tick");
                if load + cost(part) > capacity {
                    return false;
                }
                loads[tick] += cost(part);
                ticks[part] = tick as u32;
            }
            true
        };
        let (most, total) = (0..self.ticks.len())
            .map(&cost)
            .fold((0, 0), |(most, total), cost| (most.max(cost), total + cost));
        // Everything on the first tick always fits.
        let (mut least, mut enough) = (most.max(total.div_ceil(interval)).min(total), total);
        while least < enough {
            let middle = least + (enough - least) / 2;
            if fits(middle, &mut self.ticks, &mut self.loads) {
                enough = middle;
            } else {
                least = middle + 1;
            }
        }
        let fitted = fits(least, &mut self.ticks, &mut self.loads);
        debug_assert!(fitted, "a solve's parts fit {least} a tick");
    }

    /// Spreads `ordered` over `ticks` ticks by `cost`, as [`Self::fit`] does, and `rest` on the tick after
    /// them: an interval one tick longer.
    fn fit_then(&mut self, ticks: u32, ordered: &[usize], rest: &[usize], cost: impl Fn(usize) -> u32) {
        let ticks = ticks.max(1);
        self.fit(ticks, ordered, &[], |part| if rest.contains(&part) { 0 } else { cost(part) });
        self.interval = ticks + 1;
        self.loads.push(rest.iter().map(|&part| cost(part)).sum());
        for &part in rest {
            self.ticks[part] = ticks;
        }
    }

    /// Spreads `ordered` then `rest` as [`Self::fit_then`] does, over the fewest ticks up to `2 × interval
    /// − 1` that keep each of `ordered`'s ticks to `most`. Best effort: where no length does, it keeps the
    /// longest. Says whether it kept to `most`.
    fn fit_within(
        &mut self,
        interval: u32,
        ordered: &[usize],
        rest: &[usize],
        cost: impl Fn(usize) -> u32,
        most: u32,
    ) -> bool {
        let longest = (2 * interval).saturating_sub(1).max(1);
        for ticks in 1..=longest {
            self.fit_then(ticks, ordered, rest, &cost);
            if self.loads[..ticks as usize].iter().all(|&load| load <= most) {
                return true;
            }
        }
        false
    }

    /// What the heaviest tick of its interval carries.
    fn heaviest(&self) -> u32 {
        self.loads.iter().copied().max().unwrap_or_default()
    }
}

/// `count` strands' parts as a schedule packs them: in order for [`ClearanceSchedule::J1`]; for
/// [`ClearanceSchedule::Even`] in bit-reversed order (0, 8, 4, 2, 10, 6, 1, 9, … of twelve), so that
/// neighbouring strands, which lie on the shirt together and cost most together, fall on different
/// ticks wherever a spread puts more than one tick's worth of strands (M6 J1b).
fn strand_order(count: usize, schedule: ClearanceSchedule) -> impl Iterator<Item = usize> {
    let width = count.next_power_of_two();
    let bits = width.trailing_zeros();
    (0..width)
        .map(move |rank| match schedule {
            ClearanceSchedule::J1 => rank,
            _ if bits == 0 => rank,
            _ => rank.reverse_bits() >> (usize::BITS - bits),
        })
        .filter(move |&strand| strand < count)
}

struct Fit<'a> {
    mesh: &'a Mesh,
    skeleton: &'a ArchivedSkeleton,
    profile: ClearanceProfile<'a>,
}

impl Clearance {
    pub(super) fn new(
        mesh: &Mesh,
        skeleton: &ArchivedSkeleton,
        rig: &ArchivedCharacterRig,
        profile: &ClearanceProfile<'_>,
    ) -> Option<Self> {
        let profile = profile.in_model()?;
        let fit = Fit { mesh, skeleton, profile };
        let skin = mesh.skin.as_ref()?;
        if skin.joint_count as usize != skeleton.names.len()
            || skin.joint_count != rig.joint_count.to_native()
        {
            return None;
        }
        let binds = Bind::from_skin(&skin.binds);
        let point = |index: usize| {
            let position = Vec3::from_array(mesh.streams.vertex(index)?.position);
            let influence = skin.influences.get(index)?;
            Some((
                position,
                Point {
                    parts: std::array::from_fn(|i| {
                        let bind = binds[usize::from(influence.binds[i])];
                        Influence {
                            joint: usize::from(bind.joint),
                            local: bind.inverse_bind.transform_point3(position),
                            weight: f32::from(influence.weights[i]) / 255.0,
                        }
                    }),
                },
            ))
        };
        let indices = |material: &str| {
            mesh.lods.first()?.submeshes.iter().find_map(|part| {
                let slot = mesh.materials.get(part.material as usize)?;
                let start = part.first_index as usize;
                (slot.name == material).then(|| &mesh.indices[start..start + part.index_count as usize])
            })
        };
        let joint = |bone| {
            rig.humanoid
                .iter()
                .find(|entry| entry.bone == bone)
                .map(|entry| usize::from(entry.joint.to_native()))
        };
        let chest = joint(HumanBone::UpperChest)?;
        let mut shirt = Vec::new();
        let mut rest = Vec::new();
        let mut triangles = Vec::new();
        let mut mapped = vec![None; mesh.streams.len()];
        for face in indices(profile.shirt_material)?.as_chunks::<3>().0 {
            let mut triangle = [0; 3];
            for (corner, &index) in triangle.iter_mut().zip(face) {
                let index = index as usize;
                *corner = if let Some(existing) = mapped[index] {
                    existing
                } else {
                    let next = shirt.len();
                    let (position, point) = point(index)?;
                    shirt.push(point);
                    rest.push(position);
                    mapped[index] = Some(next);
                    next
                };
            }
            triangles.push(triangle);
        }
        let mut shirt_morphs = Vec::new();
        for (target, shape) in mesh.morph_targets.iter().enumerate() {
            let start = shape.first_delta as usize;
            for delta in &mesh.morph_deltas[start..start + shape.delta_count as usize] {
                let index = delta.vertex() as usize;
                let offset = Vec3::from_array(delta.position());
                if let Some(shirt_point) = mapped[index].filter(|_| offset != Vec3::ZERO) {
                    let influence = skin.influences.get(index)?;
                    let joint_offsets = std::array::from_fn(|i| {
                        binds[usize::from(influence.binds[i])].inverse_bind.transform_vector3(offset)
                    });
                    shirt_morphs.push(MorphPoint { shirt_point, target, joint_offsets });
                }
            }
        }
        let underarm = Underarm::new(&fit, &binds, &triangles, &rest, point, &shirt_morphs);
        let mut hair = indices(profile.hair_material)?.to_vec();
        hair.sort_unstable();
        hair.dedup();
        let points: Vec<_> = hair.into_iter().filter_map(|index| point(index as usize)).collect();
        let mut strands = Vec::new();
        let mut seen = [false; 12];
        for spring in rig.springs.iter().filter(|spring| spring.name.as_str() == profile.hair_spring) {
            let joints: Vec<_> = spring.joints.iter().map(|j| usize::from(j.joint.to_native())).collect();
            let tip = match &spring.tip {
                ArchivedSpringTip::Point { offset } => Some(Vec3::from_array(offset.map(|c| c.to_native()))),
                ArchivedSpringTip::Joint | ArchivedSpringTip::Extended { .. } => None,
            };
            if joints.len() + usize::from(tip.is_some()) < 2 {
                return None;
            }
            let name = skeleton.names[joints[0]].as_str();
            let id = profile.strand_id(name)?;
            if std::mem::replace(&mut seen[usize::from(id - 1)], true) {
                return None;
            }
            let candidates: Vec<_> = points
                .iter()
                .copied()
                .filter(|(_, p)| {
                    p.parts.iter().filter(|p| joints.contains(&p.joint)).map(|p| p.weight).sum::<f32>() > 0.60
                })
                .collect();
            let side = if matches!(id, 3..=7 | 12) { 1.0 } else { -1.0 };
            let front = if matches!(id, 1..=4 | 11 | 12) { 1.0 } else { -1.0 };
            let shoulder_route = match id {
                5 => joint(HumanBone::LeftUpperArm),
                10 => joint(HumanBone::RightUpperArm),
                _ => None,
            };
            let samples = spread(&candidates, 0.012 * profile.scale);
            let probe_count = samples.len() + (joints.len() + usize::from(tip.is_some()) - 1) * 6;
            strands.push(Strand {
                joints,
                tip,
                samples,
                side,
                front,
                shoulder_route,
                relief: Relief::default(),
                before_window: None,
                lay: Lay::default(),
                previous_probes: Vec::with_capacity(probe_count),
            });
        }
        if strands.len() != 12 || shirt.is_empty() || strands.iter().any(|strand| strand.samples.is_empty()) {
            return None;
        }
        let arm_joints = [
            HumanBone::LeftUpperArm,
            HumanBone::LeftLowerArm,
            HumanBone::LeftHand,
            HumanBone::RightUpperArm,
            HumanBone::RightLowerArm,
            HumanBone::RightHand,
        ]
        .map(joint);
        let limbs: Vec<_> = rig
            .colliders
            .iter()
            .filter_map(|collider| {
                let joint = usize::from(collider.joint.to_native());
                if !arm_joints.contains(&Some(joint)) {
                    return None;
                }
                let (offset, tail, radius) = match &collider.shape {
                    ArchivedColliderShape::Sphere { offset, radius } => {
                        let center = Vec3::from_array(offset.map(|v| v.to_native()));
                        (center, center, radius.to_native())
                    }
                    ArchivedColliderShape::Capsule { offset, tail, radius } => (
                        Vec3::from_array(offset.map(|v| v.to_native())),
                        Vec3::from_array(tail.map(|v| v.to_native())),
                        radius.to_native(),
                    ),
                };
                Some(Limb { joint, offset, tail, radius })
            })
            .collect();
        let residual = Residual::new(&fit, &strands, &mapped, shirt.len(), point);

        let short_face = {
            ShortFace::new(
                &fit,
                &strands,
                point,
                |joint| {
                    binds.iter().find(|bind| usize::from(bind.joint) == joint).map(|bind| bind.inverse_bind)
                },
                |index, offset| {
                    let influence = skin.influences.get(index).expect("validated face skin point");
                    std::array::from_fn(|i| {
                        binds[usize::from(influence.binds[i])].inverse_bind.transform_vector3(offset)
                    })
                },
            )
        };
        let shirt_points = vec![Vec3::ZERO; shirt.len()];
        let parts = Self::parts(strands.len());
        debug_assert!(parts <= 32, "a solve's parts are bits of a u32");
        let placed = vec![Placed::default(); limbs.len()];
        let probe_count =
            strands.iter().map(|strand| strand.previous_probes.capacity()).max().unwrap_or_default();
        let strands_built = strands
            .iter()
            .map(|strand| Built {
                probes: Vec::with_capacity(strand.previous_probes.capacity()),
                ..Built::default()
            })
            .collect();
        let garment = Garment::new(&rest, &triangles);
        Some(Self {
            chest,
            shirt,
            shirt_morphs,
            triangles,
            limbs,
            strands,
            ahead_garment: garment.clone(),
            garment,
            posed_shirt: shirt_points.clone(),
            previous_shirt: shirt_points,
            posed_limbs: placed.clone(),
            previous_limbs: placed.clone(),
            ahead_limbs: placed,
            probes: Vec::with_capacity(probe_count),
            ahead_probes: Vec::with_capacity(probe_count),
            has_history: false,
            waking: false,
            residual,
            short_face,
            underarm,
            forecast: 0.0,
            pending: vec![0.0; parts],
            held: vec![0.0; parts],
            last: None,
            paused: 0,
            phase: 0,
            spread: Spread::new(parts),
            fitted: None,
            schedule: ClearanceSchedule::Even,
            entry_spread: Spread::new(parts),
            entering: false,
            ranking: false,
            shirt_first: false,
            search: ClearanceSearch::Bounded,
            measures: ClearanceMeasures::default(),
            built: strands_built,
            masks: Vec::with_capacity(probe_count),
            ahead_masks: Vec::with_capacity(probe_count),
            around: Around::NOBODY,
            who: Vec::with_capacity(probe_count),
            ahead_who: Vec::with_capacity(probe_count),
            soon: 0,
        })
    }

    /// How many parts a solve has with `strands`: the garment posed, its envelopes' axes, each strand,
    /// the residual and each of the face's locks.
    fn parts(strands: usize) -> usize {
        STRANDS + strands + 1 + LOCKS
    }

    fn strand_part(strand: usize) -> usize {
        STRANDS + strand
    }

    fn residual_part(&self) -> usize {
        STRANDS + self.strands.len()
    }

    fn face_part(&self, lock: usize) -> usize {
        self.residual_part() + 1 + lock
    }

    /// Every part, a bit each.
    fn every_part(&self) -> u32 {
        u32::MAX >> (32 - self.pending.len())
    }

    /// The parts the strands read, and the strands: the garment posed, its envelopes' axes and each strand,
    /// which a reset entry solves on its frame when it solves the chain ([`SpringEntry::Chain`]).
    fn chain_parts(&self) -> u32 {
        (1 << self.residual_part()) - 1
    }

    /// What a part of the solve costs at `interval` by `costs`, for [`Spread`] to balance. The forecast
    /// envelope's axes cost nothing where the interval is too long for a forecast, and a part absent
    /// nothing.
    fn cost(&self, part: usize, interval: u32, costs: &Costs) -> u32 {
        match part {
            POSE => costs.pose,
            AXES..AHEAD_AXES => costs.axis,
            AHEAD_AXES..STRANDS => {
                if interval < 4 {
                    costs.ahead_axis
                } else {
                    0
                }
            }
            _ if part < self.residual_part() => costs.strand,
            _ if part == self.residual_part() => self.residual.as_ref().map_or(0, |_| costs.residual),
            _ => self.short_face.as_ref().map_or(0, |_| costs.lock),
        }
    }

    /// Every part's cost at `interval` by `costs`.
    fn costs(&self, interval: u32, costs: &Costs) -> [u32; 32] {
        let mut each = [0; 32];
        for (part, cost) in each.iter_mut().enumerate().take(self.pending.len()) {
            *cost = self.cost(part, interval, costs);
        }
        each
    }

    /// The parts that read what parts before them solve, in the order a spread packs them: the garment
    /// posed, its envelopes' axes, the strands in the schedule's order ([`strand_order`]) and the residual.
    /// How many there are, and the face's locks after them, which read only the strands and go anywhere
    /// after them.
    fn order(&self) -> ([usize; 32], usize) {
        let mut order = [0; 32];
        let parts = (POSE..STRANDS)
            .chain(strand_order(self.strands.len(), self.schedule).map(Self::strand_part))
            .chain(std::iter::once(self.residual_part()))
            .chain(self.face_part(0)..self.pending.len());
        let mut count = 0;
        for (slot, part) in order.iter_mut().zip(parts) {
            *slot = part;
            count += 1;
        }
        (order, count - (self.pending.len() - self.face_part(0)))
    }

    /// Spreads its solve over `interval` as its schedule weighs the parts ([`Spread::fit`]).
    fn fit(&mut self, interval: u32) {
        let costs = match self.schedule {
            ClearanceSchedule::Even | ClearanceSchedule::SplitChain => Costs::MEASURED,
            ClearanceSchedule::J1 => Costs::H5,
        };
        let costs = self.costs(interval, &costs);
        let (order, ordered) = self.order();
        let parts = self.pending.len();
        self.spread.fit(interval, &order[..ordered], &order[ordered..parts], |part| costs[part]);
        self.fitted = Some((interval, self.schedule));
    }

    /// Begins an interval at `interval`: on [`ClearanceSchedule::Even`], one begun with strands that haven't
    /// solved since a cut takes [`Self::entry_spread`] until it ends (M6 J1b). It spreads the parts the
    /// strands read and the strands at a cut's costs, as evenly as their order allows, over the fewest
    /// ticks that keep each to the interval's own heaviest tick and one strand more (at most twice the
    /// interval, less a tick), then the residual and the face's locks on the tick after. A strand's first
    /// solve after a cut searches every turn it may take, several times a steady one, so the twelve on
    /// one tick, as the interval's own spread puts them, were Desktop-Low's worst frame. A chained entry
    /// ([`SpringEntry::Chain`]) puts them on [`CHAIN_TICKS`] instead, the entry's own tick, and the rest on
    /// the tick after: J1's chain, without the interval's own strands' tick due again on the next frame.
    /// [`ClearanceSchedule::SplitChain`]'s chain takes [`SPLIT_CHAIN_TICKS`], its strands ranked as a seeded
    /// entry's are, with the shirt's first ([`Self::shirt_first`]).
    fn begin(&mut self, interval: u32, entry: SpringEntry) {
        self.phase = 0;
        self.ranking = false;
        self.shirt_first = false;
        let cut = (0..self.strands.len()).any(|strand| self.pending[Self::strand_part(strand)] >= CUT);
        self.entering = self.schedule != ClearanceSchedule::J1 && cut;
        if !self.entering {
            return;
        }
        let costs = self.costs(interval, &Costs::ACROSS_A_CUT);
        let (order, ordered) = self.order();
        let (chain, rest) = order[..self.pending.len()].split_at(ordered - 1);
        let cost = |part: usize| costs[part];
        if entry == SpringEntry::Chain {
            let split = self.schedule == ClearanceSchedule::SplitChain;
            let ticks = if split { SPLIT_CHAIN_TICKS } else { CHAIN_TICKS };
            self.entry_spread.fit_then(ticks, chain, rest, cost);
            self.ranking = split;
            self.shirt_first = split;
            return;
        }
        let most = self.spread.heaviest() + Costs::ACROSS_A_CUT.strand;
        self.entry_spread.fit_within(interval, chain, rest, cost, most);
        self.ranking = true;
    }

    /// Spreads its solve as `schedule` says from the next interval it fits ([`ClearanceSchedule`]).
    pub(super) fn set_schedule(&mut self, schedule: ClearanceSchedule) {
        self.schedule = schedule;
    }

    /// Whom her strands keep out of from the next update, in the model's space and by key.
    pub(super) fn tell(&mut self, others: &[Outside]) {
        self.around.tell(others);
    }

    /// Searches a strand's turns as `search` says from the next update ([`ClearanceSearch`]).
    pub(super) fn set_search(&mut self, search: ClearanceSearch) {
        self.search = search;
    }

    /// What it has measured since it was last asked, which it forgets.
    pub(super) fn take_measures(&mut self) -> ClearanceMeasures {
        std::mem::take(&mut self.measures)
    }

    pub(super) fn reset(&mut self) {
        if let Some(residual) = &mut self.residual {
            residual.reset();
        }
        if let Some(face) = &mut self.short_face {
            face.reset();
        }
        if let Some(underarm) = &mut self.underarm {
            underarm.reset();
        }
        self.around.forget();
        self.has_history = false;
        self.waking = false;
        self.pending.fill(0.0);
        self.held.fill(0.0);
        self.last = None;
        for strand in &mut self.strands {
            strand.relief = Relief::default();
            strand.before_window = None;
            strand.lay = Lay::default();
            strand.previous_probes.clear();
        }
    }

    pub(super) fn sleep(&mut self) {
        // The character may return before its owner clock has advanced. Keep the drawn
        // orientation and discard only the motion estimate, which has a gap now.
        self.around.forget();
        self.has_history = false;
        self.waking = true;
        // A part that hasn't solved since a cut still lands as across it when it does.
        for pending in &mut self.pending {
            *pending = if *pending >= CUT { CUT } else { 0.0 };
        }
        // A forecast from where a strand last solved would take the gap for a tick's motion.
        for strand in &mut self.strands {
            strand.previous_probes.clear();
            // Whoever it was on its way past may be gone by the time it wakes.
            strand.lay = Lay::default();
        }
        self.last = None;
        if let Some(residual) = &mut self.residual {
            residual.sleep();
        }
        if let Some(face) = &mut self.short_face {
            face.sleep();
        }
    }

    /// An entry settled by solving ([`SpringEntry::Settle`]): every part, over the time slept after a
    /// wake, or as across a cut. Says how many parts it solved, and that it solved them all.
    pub(super) fn settle(&mut self, pose: &mut CharacterPose, wake_elapsed: f32) -> (u32, bool) {
        let elapsed = self.waking.then_some(wake_elapsed);
        self.waking = false;
        self.solve_all(pose, elapsed)
    }

    /// An entry seeded ([`SpringEntry::Seed`], M6 J1): it keeps what it holds (nothing after a cut, what it
    /// last drew after a wake), and its interval begins at `ticks`, so this update solves only the parts
    /// on the interval's first tick, as [`Self::update`] at `interval` would on any, and the rest on theirs.
    /// Each part's first solve takes the time slept after a wake, as a settled entry's would, or no time
    /// across a cut, so it goes where a cut's solve puts it at once. A part too far away to solve before
    /// then eases in when it does. With `chain` ([`SpringEntry::Chain`]) an entry that holds nothing, a reset
    /// rather than a wake, also solves the garment, its axes and the strands on its frame ([`Self::begin`];
    /// beside the interval's first tick on [`ClearanceSchedule::J1`]), so no strand lies as the animation
    /// put it. Says what it solved, as [`Self::update`].
    pub(super) fn enter(
        &mut self,
        pose: &mut CharacterPose,
        ticks: f64,
        interval: Option<u32>,
        wake_elapsed: f32,
        chain: bool,
    ) -> (u32, bool) {
        let reset = !self.waking;
        let since = if reset { CUT } else { f64::from(wake_elapsed) };
        self.waking = false;
        for pending in &mut self.pending {
            // A wake keeps a part's cut since it slept.
            *pending = if *pending >= CUT { CUT } else { since };
        }
        if reset {
            self.held.fill(0.0);
        } else {
            self.count_held(interval, 1.0);
        }
        self.last = None;
        // J1's chain solves beside the interval's first tick. The shipped schedule's entry spread puts the
        // whole chain on the entry's tick and the rest on the next ([`Self::begin`]); `SplitChain` the chain
        // over the entry's tick and the next.
        let also =
            if chain && reset && self.schedule == ClearanceSchedule::J1 { self.chain_parts() } else { 0 };
        let entry = if chain { SpringEntry::Chain } else { SpringEntry::Seed };
        self.solve(pose, ticks, wake_elapsed, interval, entry, also)
    }

    /// Solves every part over `elapsed`, `None` across a cut.
    fn solve_all(&mut self, pose: &mut CharacterPose, elapsed: Option<f32>) -> (u32, bool) {
        self.around.place(pose.model()[self.chest].inverse(), elapsed.unwrap_or(0.0));
        self.soon = 0;
        self.pending.fill(0.0);
        let due = self.run(pose, self.every_part(), elapsed.unwrap_or(0.0), |_| elapsed);
        self.solved(due);
        (due.count_ones(), true)
    }

    /// Notes the parts in `due` as solved now ([`Self::held`]).
    fn solved(&mut self, due: u32) {
        for (part, held) in self.held.iter_mut().enumerate() {
            if due & 1 << part != 0 {
                *held = 0.0;
            }
        }
    }

    /// Solves the parts whose ticks in `interval` have come round since the update before, each taking
    /// every tick drawn since it last solved as its elapsed time, and writes what the others last
    /// solved. An interval of 1 solves every part on every update with `span`, the ticks since the
    /// last, and `None` holds. `entry` says what the first update at an interval does ([`Self::due`]).
    /// Says how many parts it solved, and whether that was every one.
    pub(super) fn update(
        &mut self,
        pose: &mut CharacterPose,
        ticks: f64,
        span: f64,
        interval: Option<u32>,
        entry: SpringEntry,
    ) -> (u32, bool) {
        for pending in &mut self.pending {
            *pending += span;
        }
        self.count_held(interval, span);
        self.solve(pose, ticks, span as f32, interval, entry, 0)
    }

    /// Counts `span` ticks drawn at `interval` toward what [`Self::due`] starves a part by. Ticks no interval runs
    /// on (taking turns, past the far band, asleep) add nothing and forget nothing: a lead that comes back often
    /// enough to begin its interval again every time still reaches the parts on its later ticks.
    fn count_held(&mut self, interval: Option<u32>, span: f64) {
        if interval.is_some() {
            for held in &mut self.held {
                *held += span;
            }
        }
    }

    /// [`Self::update`], solving `also` beside what is due where it solves at all.
    fn solve(
        &mut self,
        pose: &mut CharacterPose,
        ticks: f64,
        draw_dt: f32,
        interval: Option<u32>,
        entry: SpringEntry,
        also: u32,
    ) -> (u32, bool) {
        self.around.place(pose.model()[self.chest].inverse(), draw_dt);
        self.soon = 0;
        let due = match interval {
            None => {
                // A cut long enough past that it isn't solved before it holds eases in when it solves.
                for pending in self.pending.iter_mut().filter(|pending| **pending >= CUT) {
                    *pending = 0.0;
                }
                self.paused = self.last.map_or(0, |last| ticks.floor() as i64 - last);
                0
            }
            Some(0 | 1) => {
                self.last = None;
                self.every_part()
            }
            Some(interval) => {
                let due = self.due(ticks.floor() as i64, interval, entry) | also;
                self.soon = self.sooner(due);
                due | self.soon
            }
        };
        let due = self.run(pose, due, draw_dt, |pending| (pending < CUT).then_some(pending as f32));
        self.solved(due);
        (due.count_ones(), due != 0 && due == self.every_part())
    }

    /// The parts due at `tick`, a bit each: those on the ticks of `interval` this update reaches from
    /// where the last left off. An interval runs to its end before the next begins, so its parts solve
    /// in their order even where a frame draws more than one tick, and its last frame leaves any ticks
    /// over. One a whole interval late solves every part and begins the next (an entry's spread, which
    /// runs longer, ends at its own end like any). The first update at an
    /// interval (after an entry, a return to the lead or a new fit) begins one on `tick`, solving that
    /// tick's parts, or, for an entry settled by solving, solves every part and begins the next at the
    /// tick after.
    fn due(&mut self, tick: i64, interval: u32, entry: SpringEntry) -> u32 {
        if self.fitted != Some((interval, self.schedule)) {
            self.fit(interval);
            // An interval already begun begins again at its first tick. An entry's spread runs on to its end
            // instead: begun again by a lead straddling a band's edge, its later ticks' strands never came
            // round until starved, and then all on one tick, the swap back's spike again (M6 J1b).
            if self.last.is_some() && !self.entering {
                self.begin(interval, entry);
            }
        }
        // A hold past the far band isn't lateness, which would solve every part on the frame of the return. Back
        // after a whole interval of it, a lead begins one, as on any return. Back sooner, it goes on where it
        // left off: begun again each time, one straddling the band's edge would leave the parts on its later
        // ticks to wait until they starve.
        let paused = std::mem::take(&mut self.paused);
        self.last = self.last.filter(|_| paused < i64::from(interval)).map(|last| last + paused);
        let ticks = match self.last {
            None if entry == SpringEntry::Settle => {
                self.last = Some(tick);
                self.phase = 0;
                return self.every_part();
            }
            // The interval's first tick, as if the last update had ended the one before on the tick before.
            None => {
                self.begin(interval, entry);
                1
            }
            Some(last) => tick - last,
        };
        if ticks <= 0 {
            return 0;
        }
        self.last = Some(tick);
        let spread = if self.entering { &self.entry_spread } else { &self.spread };
        let length = spread.interval;
        // Late by the interval, not an entry spread's length: a phone's two ticks a frame over the chain's
        // two would otherwise solve the whole on the frame after a cut.
        if ticks >= i64::from(interval) {
            self.phase = 0;
            self.entering = false;
            return self.every_part();
        }
        let from = self.phase;
        let to = (from + ticks as u32).min(length);
        let mut due = 0;
        for (part, &at) in spread.ticks.iter().enumerate() {
            if (from..to).contains(&at) {
                due |= 1 << part;
            }
        }
        // The end of an entry's interval begins the interval's own at the tick after.
        self.phase = if to == length { 0 } else { to };
        let entering = self.entering;
        self.entering &= to < length;
        // A part held two whole intervals is due whatever its tick: an interval begun again every frame or
        // two (a lead straddling a band's edge, leaving and coming back, waking at a frustum's edge) would
        // otherwise never reach the parts on its later ticks (M6 J1). An entry's spread, kept as the interval
        // shortens, starves by its own length instead: at the shorter interval's it would bring every strand
        // left on its later ticks due at once (M6 J1b).
        let mut starved = 2.0 * f64::from(interval);
        if entering {
            starved = starved.max(f64::from(length));
        }
        for (part, &held) in self.held.iter().enumerate() {
            if held >= starved {
                due |= 1 << part;
            }
        }
        due
    }

    pub(super) fn continue_from(&mut self, old: &Self) {
        let same = self.chest == old.chest
            && self.shirt == old.shirt
            && self.shirt_morphs == old.shirt_morphs
            && self.triangles == old.triangles
            && self.limbs == old.limbs
            && self.strands.len() == old.strands.len()
            && self.strands.iter().zip(&old.strands).all(|(a, b)| {
                a.joints == b.joints
                    && a.tip == b.tip
                    && a.samples == b.samples
                    && a.shoulder_route == b.shoulder_route
            });
        if !same {
            self.reset();
            self.waking = true;
            return;
        }
        if let Some(underarm) = &mut self.underarm {
            underarm.continue_from(old.underarm.as_ref());
        }
        if let (Some(residual), Some(old)) = (&mut self.residual, &old.residual) {
            residual.continue_from(old);
        }
        if let (Some(face), Some(old)) = (&mut self.short_face, &old.short_face) {
            face.continue_from(old);
        }
        self.has_history = old.has_history;
        self.waking = old.waking;
        self.pending.copy_from_slice(&old.pending);
        self.held.copy_from_slice(&old.held);
        // This one's garment has no envelope yet, so its next update begins an interval (or, settled by
        // solving, solves every part), the garment's motion measured from where the old one last posed it.
        self.last = None;
        self.garment.forget_reads();
        self.ahead_garment.forget_reads();
        self.posed_shirt.copy_from_slice(&old.posed_shirt);
        self.posed_limbs.copy_from_slice(&old.posed_limbs);
        for (new, old) in self.strands.iter_mut().zip(&old.strands) {
            new.relief = old.relief;
            new.before_window = old.before_window;
            new.lay = old.lay;
            new.previous_probes.clone_from(&old.previous_probes);
        }
    }

    pub(super) fn underarm_morph(&self) -> Option<(&'static str, usize)> {
        self.underarm.as_ref().map(Underarm::morph_slot)
    }

    pub(super) fn protected_write(&self, conflicts: impl Fn(usize) -> bool) -> Option<(&'static str, usize)> {
        self.strands
            .iter()
            .map(|strand| strand.joints[0])
            .find(|&joint| conflicts(joint))
            .map(|joint| ("garment relief", joint))
            .or_else(|| {
                self.residual
                    .as_ref()
                    .and_then(|residual| residual.protected_write(&conflicts))
                    .map(|joint| ("garment residual", joint))
            })
            .or_else(|| {
                self.short_face
                    .as_ref()?
                    .protected_write(conflicts)
                    .map(|joint| ("short face clearance", joint))
            })
    }

    /// Solves the parts in `due`, a bit each, on the pose as it is now, each over `elapsed` of the ticks
    /// drawn since it last solved, and writes what the others last solved, as offsets on the pose as it
    /// is now. Parts go in order, so a strand solved here sees this frame's envelopes if they solved,
    /// and the residual and the face this frame's strands. Says what it solved: `due`, ordered by an
    /// entry's ranking, and the strands its window turned. Searches as [`Self::search`] says: checked, it
    /// solves on a copy by the full search first, then by the bounded one, and counts any bit they differ in.
    fn run(
        &mut self,
        pose: &mut CharacterPose,
        due: u32,
        draw_dt: f32,
        elapsed: impl Fn(f64) -> Option<f32>,
    ) -> u32 {
        if self.search != ClearanceSearch::Checked {
            return self.run_as(pose, due, draw_dt, &elapsed, self.search == ClearanceSearch::Bounded);
        }
        let mut full = self.clone();
        let mut full_pose = pose.clone();
        let full_due = full.run_as(&mut full_pose, due, draw_dt, &elapsed, false);
        let solved = self.run_as(pose, due, draw_dt, &elapsed, true);
        if solved != full_due || !self.solved_as(&full) || !same_pose(pose, &full_pose) {
            self.measures.search_misses += 1;
        }
        solved
    }

    /// Whether it holds what `other` holds, bit for bit, but for what each has measured. The probes, the
    /// posed garment and arms and the residual's, face's and underarm's state compare by their printing:
    /// `Debug` writes each float so that it reads back to the same bits, and tells -0 from 0, so two that
    /// print alike hold the same bits (but for a NaN's payload). Only the checked arm calls it.
    fn solved_as(&self, other: &Self) -> bool {
        let printed = |value: &dyn std::fmt::Debug| format!("{value:?}");
        let alike = |a: &dyn std::fmt::Debug, b: &dyn std::fmt::Debug| printed(a) == printed(b);
        let relief = |relief: &Relief| (bits(relief.rotation), relief.direction.to_array().map(f32::to_bits));
        self.strands.len() == other.strands.len()
            && self.strands.iter().zip(&other.strands).all(|(a, b)| {
                relief(&a.relief) == relief(&b.relief)
                    && a.before_window.as_ref().map(relief) == b.before_window.as_ref().map(relief)
                    && alike(&a.previous_probes, &b.previous_probes)
                    && alike(&a.lay, &b.lay)
            })
            && self
                .pending
                .iter()
                .map(|ticks| ticks.to_bits())
                .eq(other.pending.iter().map(|ticks| ticks.to_bits()))
            && self
                .held
                .iter()
                .map(|ticks| ticks.to_bits())
                .eq(other.held.iter().map(|ticks| ticks.to_bits()))
            && (self.last, self.phase, self.entering, self.ranking, self.shirt_first)
                == (other.last, other.phase, other.entering, other.ranking, other.shirt_first)
            && self.forecast.to_bits() == other.forecast.to_bits()
            && self.spread == other.spread
            && self.entry_spread == other.entry_spread
            && alike(&self.posed_shirt, &other.posed_shirt)
            && alike(&self.posed_limbs, &other.posed_limbs)
            && alike(&self.residual, &other.residual)
            && alike(&self.short_face, &other.short_face)
            && alike(&self.underarm, &other.underarm)
    }

    /// [`Self::run`], by the bounded search where `bounded`, or else the full one.
    fn run_as(
        &mut self,
        pose: &mut CharacterPose,
        mut due: u32,
        draw_dt: f32,
        elapsed: &impl Fn(f64) -> Option<f32>,
        bounded: bool,
    ) -> u32 {
        // Posing the garment moves no joint, so the chest's frame stands through it.
        let chest_from_model = pose.model()[self.chest].inverse();
        let draw_dt = draw_dt.clamp(0.0, 2.0);
        match take(&mut self.pending, due, POSE, elapsed) {
            Some(elapsed) => self.pose_garment(pose, chest_from_model, elapsed),
            None => {
                if let Some(underarm) = &self.underarm {
                    underarm.hold(pose);
                }
            }
        }
        // An envelope the strands read in this update rasters only what they read; one they read on a
        // later tick rasters whole now, on its axis's own tick.
        let strands = (STRANDS..self.residual_part()).fold(0, |bits, part| bits | 1 << part);
        let whole = due & strands == 0;
        for axis in 0..3 {
            if take(&mut self.pending, due, AXES + axis, elapsed).is_some() {
                self.garment.refit_axis(axis, whole);
            }
            if take(&mut self.pending, due, AHEAD_AXES + axis, elapsed).is_some() && self.forecast > 0.0 {
                self.ahead_garment.refit_axis(axis, whole);
            }
        }
        // Each strand's probes are built at most once an update by the bounded search: nothing from here to
        // the pose's `finish` below moves a joint.
        self.built.resize_with(self.strands.len(), Built::default);
        for built in &mut self.built {
            built.fresh = false;
        }
        // An entry's strands take the spread's ticks deepest in first, once the garment and its three axes
        // have posed since the entry: at interval 8 the spread puts the last axis on its second tick, and a
        // tile from before the cut would rank by where the shirt was.
        let ranked = self.ranking && self.entering && (POSE..AHEAD_AXES).all(|part| self.pending[part] < CUT);
        let mut depths = None;
        if ranked {
            self.ranking = false;
            let (ordered, measured) =
                self.deepest_first(pose, chest_from_model, due, !self.shirt_first, bounded);
            due = ordered;
            depths = bounded.then_some(measured);
        }
        // The entry's window: on each later tick of an entry's spread, and on a split chain's own tick, a
        // strand not solved since the entry, nor due, that lies in as it holds turns out now, as a steady
        // solve over the ticks since the entry at a cut's reach, and keeps its cut: on its own tick it solves
        // as across the cut from what it held before ([`Self::lying_in`], M6 J1c). On a split chain's own
        // tick the ranking has just measured each such strand as it holds, which the bounded search reads.
        let window = if self.entering && (!ranked || self.shirt_first) {
            self.lying_in(pose, chest_from_model, due, self.shirt_first, depths.as_ref(), bounded)
        } else {
            0
        };
        let chest = Frame::of(&pose.model()[self.chest]);
        let forecast = self.forecast;
        let mut limb_bins = None;
        let predict = |now: Vec3, before: Vec3| now + ((now - before) * forecast).clamp_length_max(0.07);
        let mut wrote = false;
        for (index, strand) in self.strands.iter_mut().enumerate() {
            let joint = strand.joints[0];
            let part = Self::strand_part(index);
            let since = if window & 1 << index != 0 {
                strand.before_window.get_or_insert(strand.relief);
                Some(Since::Window((self.pending[part] - CUT) as f32))
            } else {
                take(&mut self.pending, due, part, elapsed).map(|elapsed| match elapsed {
                    None => {
                        if let Some(held) = strand.before_window.take() {
                            strand.relief = held;
                        }
                        Since::Cut
                    }
                    Some(dt) => {
                        strand.before_window = None;
                        // One solved before its tick may be again in the next frame, so it turns by this one's share.
                        Since::Ticks(if self.soon & 1 << part != 0 { dt.min(draw_dt) } else { dt })
                    }
                })
            };
            if let Some(since) = since {
                let built = &mut self.built[index];
                let Some(along) =
                    build(built, strand, pose.model(), chest_from_model, bounded, &mut self.measures)
                else {
                    continue;
                };
                self.probes.clear();
                self.probes.extend_from_slice(&built.probes);
                self.ahead_probes.clear();
                // The garment's forecast is over its own ticks. A strand held longer, as past the far band, has
                // no motion of its own to forecast from, as the garment hasn't once it's held as long.
                let is_late = matches!(since, Since::Ticks(dt) if dt >= FORECAST_TICKS);
                if forecast > 0.0 && !is_late {
                    self.ahead_probes.extend(self.probes.iter().zip(&strand.previous_probes).map(
                        |(now, before)| Probe {
                            fixed: predict(now.fixed, before.fixed),
                            rotating: predict(now.rotating, before.rotating),
                            radius: now.radius,
                        },
                    ));
                }
                strand.previous_probes.clear();
                strand.previous_probes.extend_from_slice(&self.probes);
                let excursion = match since {
                    Since::Ticks(dt) => (dt.min(2.0) * MAX_TURN_PER_TICK).to_radians(),
                    Since::Cut | Since::Window(_) => 0.55,
                };
                let filter = |probe: &Probe, garment: &Garment, limbs: &[Placed]| {
                    let point = probe.fixed + strand.relief.rotation * probe.rotating;
                    let margin = excursion * probe.rotating.length() + probe.radius + GARMENT_MARGIN;
                    garment.within(point, margin)
                        || limbs.iter().any(|limb| {
                            point.distance_squared(limb.nearest(point)) <= (limb.radius + margin).powi(2)
                        })
                };
                let held = strand.relief.rotation;
                // Every turn the solve measures lies within its limit of what the strand held.
                let turn = (turn_limit(since) * (1.0 + REACH_TURN_SLACK) + REACH_TURN_DEGREES).to_radians();
                let (around, measures) = (&self.around, &mut self.measures);
                around.now.cull(&mut self.probes, &mut self.who, held, turn, measures, |probe| {
                    filter(probe, &self.garment, &self.posed_limbs)
                });
                around.ahead.cull(
                    &mut self.ahead_probes,
                    &mut self.ahead_who,
                    held,
                    turn,
                    measures,
                    |probe| filter(probe, &self.ahead_garment, &self.ahead_limbs),
                );
                // Take the outer locks around the sleeve as it moves from back to front.
                // The forward edge of the upper arm is about 4 cm ahead of its pivot.
                let pivot =
                    |joint: usize| chest_from_model.transform_point3(pose.model()[joint].translation.into());
                let pivots = || strand_pivots(strand, pose.model(), chest_from_model);
                let route = strand.shoulder_route.map(|arm| {
                    let middle = pivots()
                        .nth((strand.joints.len() + usize::from(strand.tip.is_some())) / 2 - 1)
                        .expect("a strand has two pivots");
                    let fore = ((middle.z - pivot(arm).z - 0.04) / 0.06).clamp(-0.8, 0.8);
                    Vec3::new(strand.side, 0.3, fore)
                });
                let (current_limbs, ahead_limbs) = limb_bins.get_or_insert_with(|| {
                    (
                        LimbBins::new(&self.posed_limbs, bounded),
                        LimbBins::new(if forecast > 0.0 { &self.ahead_limbs } else { &[] }, bounded),
                    )
                });
                // The bounded search tests a probe only against the arms its solve's turns can bring it within
                // reach of, found once the solve measures a second turn.
                let cull = bounded && self.posed_limbs.len() <= 32;
                let (mut measured, mut outward) = (0, ClearanceMeasures::default());
                // Once they've let go there's nobody to go past.
                strand.lay.goes_to = strand.lay.goes_to.filter(|_| !self.around.now.is_empty());
                if let Some(place) = strand.lay.goes_to {
                    strand.relief =
                        Relief { rotation: limited_turn(held, place, turn_limit(since)), ..strand.relief };
                } else {
                    strand.relief = choose(
                        strand.relief,
                        since,
                        along,
                        strand.side,
                        strand.front,
                        route,
                        bounded,
                        |rotation, loses| {
                            measured += 1;
                            if cull && measured == 2 {
                                reach_masks(
                                    &mut self.masks,
                                    &self.probes,
                                    &self.posed_limbs,
                                    held,
                                    turn,
                                    &mut self.measures,
                                );
                                reach_masks(
                                    &mut self.ahead_masks,
                                    &self.ahead_probes,
                                    &self.ahead_limbs,
                                    held,
                                    turn,
                                    &mut self.measures,
                                );
                            }
                            let masked = cull && measured >= 2;
                            let current = depth_of(
                                rotation,
                                &mut self.garment,
                                current_limbs,
                                (&self.around.now, &self.who),
                                (&self.probes, masked.then_some(&self.masks[..])),
                                &mut self.measures,
                                loses.map(|loses| move |present| loses(present, 0.0)),
                            )?;
                            let ahead = depth_of(
                                rotation,
                                &mut self.ahead_garment,
                                ahead_limbs,
                                (&self.around.ahead, &self.ahead_who),
                                (&self.ahead_probes, masked.then_some(&self.ahead_masks[..])),
                                &mut self.measures,
                                loses.map(|loses| move |ahead| loses(current, ahead)),
                            )?;
                            Some((current, ahead))
                        },
                        self.who.iter().any(|&who| who != 0).then_some(|rotation| {
                            around.now.way_out(&self.probes, &self.who, rotation, &mut outward)
                        }),
                    );
                    self.measures = self.measures.plus(outward);
                }
                if let Some(residual) = &self.residual {
                    residual.bound_primary(index, &mut strand.relief.rotation, draw_dt);
                }
                if self.around.now.is_empty() {
                    strand.lay = Lay::default();
                } else {
                    let (around, measures) = (&self.around.now, &mut self.measures);
                    let turned = [held, strand.relief.rotation];
                    strand.lay.note(&built.probes, around, turned, turn_limit(since), measures);
                    strand.lay.look_past(along, |turn| {
                        around.ask(&built.probes, &mut self.who, turn, measures);
                        let others = (around, &self.who[..]);
                        let lies_in = Some(|deep: f32| deep > CLEAR);
                        let garment = &mut self.garment;
                        depth_of(
                            turn,
                            garment,
                            current_limbs,
                            others,
                            (&built.probes, None),
                            measures,
                            lies_in,
                        )
                        .is_some()
                    });
                }
            }
            wrote |= write_relief(pose, chest, joint, strand.relief);
        }
        if wrote {
            pose.finish();
        }
        let residual_part = self.residual_part();
        if let Some(residual) = &mut self.residual {
            match take(&mut self.pending, due, residual_part, elapsed) {
                Some(elapsed) => residual.apply(
                    pose,
                    chest_from_model,
                    &self.strands,
                    &self.posed_shirt,
                    &self.previous_shirt,
                    residual::Step { elapsed, draw_dt },
                ),
                None => residual.hold(pose, chest_from_model, &self.strands, draw_dt),
            }
        }
        let face_part = self.face_part(0);
        if let Some(face) = &mut self.short_face {
            let elapsed = std::array::from_fn(|lock| {
                take(&mut self.pending, due, face_part + lock, elapsed).unwrap_or(Some(0.0))
            });
            face.apply(pose, &self.strands, elapsed);
        }
        // The window's strands count as solved, though their cut stands.
        due | window << STRANDS
    }

    /// The strand to solve before its tick, a bit, of those not in `due`: one on its way past somebody, or the one that has come
    /// deepest into anybody since it solved, by its probes as they were then. None where nobody is told or none has by more than
    /// [`SOON`].
    fn sooner(&mut self, due: u32) -> u32 {
        if self.around.now.is_empty() || self.entering {
            return 0;
        }
        // No tick takes more strands than the interval's busiest has of its own.
        let strands = ((1 << self.strands.len()) - 1) << STRANDS;
        let of = |tick: u32| {
            let parts = self.spread.ticks.iter().enumerate();
            parts.fold(0, |parts, (part, &on)| parts | u32::from(on == tick) << part)
        };
        let busiest = (0..self.spread.interval).map(|tick| (of(tick) & strands).count_ones()).max();
        if (due & strands).count_ones() >= busiest.unwrap_or_default() {
            return 0;
        }
        let mut deepest = (SOON, 0);
        for (index, strand) in self.strands.iter().enumerate() {
            let part = Self::strand_part(index);
            if due & 1 << part != 0 || self.pending[part] <= 0.0 || self.pending[part] >= CUT {
                continue;
            }
            if strand.lay.goes_to.is_some() {
                return 1 << part;
            }
            if !self.around.now.is_about(strand.lay.about) {
                continue;
            }
            let held = strand.relief.rotation;
            let deep = self.around.now.deepest(&strand.previous_probes, held, &mut self.measures);
            if deep - strand.lay.deep > deepest.0 {
                deepest = (deep - strand.lay.deep, 1 << part);
            }
        }
        deepest.1
    }

    /// Orders an entry's spread by what its strands need: each strand not solved since the cut, by how
    /// deep it lies in the garment just posed, the arms and whoever holds her as the animation put it (the
    /// solver's own measure, [`penetration`]), takes the spread's strand ticks deepest first, so a strand through the
    /// shirt solves on the entry's first ticks and one lying clear waits, the deepest taking the ticks in
    /// turn ([`deepest_first`]). The ticks are the same, so the loads are. With `through`, every strand
    /// lying in at all solves now where any strand does. Says what is due now, as `due` with its strands
    /// so ordered, and each strand's depth as it holds (0 for one solved since the cut).
    fn deepest_first(
        &mut self,
        pose: &CharacterPose,
        chest_from_model: Affine3A,
        due: u32,
        through: bool,
        bounded: bool,
    ) -> (u32, [f32; 32]) {
        let count = self.strands.len();
        let mut depths = [0.0; 32];
        let current_limbs = LimbBins::new(&self.posed_limbs, bounded);
        let mut cut = 0;
        for (index, strand) in self.strands.iter().enumerate() {
            if self.pending[Self::strand_part(index)] < CUT {
                continue;
            }
            cut |= 1 << index;
            let built = &mut self.built[index];
            if build(built, strand, pose.model(), chest_from_model, bounded, &mut self.measures).is_some() {
                let held = strand.relief.rotation;
                self.around.now.ask(&built.probes, &mut self.who, held, &mut self.measures);
                depths[index] = penetration(
                    held,
                    &mut self.garment,
                    &current_limbs,
                    (&self.around.now, &self.who),
                    &built.probes,
                    &mut self.measures,
                );
            }
        }
        let strands = (1 << count) - 1;
        let ticks = &mut self.entry_spread.ticks[STRANDS..STRANDS + count];
        let ordered = deepest_first(ticks, &depths[..count], cut, due >> STRANDS & strands, through);
        (due & !(strands << STRANDS) | ordered << STRANDS, depths)
    }

    /// The entry's window (M6 J1b): the strands not solved since the entry, nor due now, that lie in the
    /// shirt, an arm or whoever holds her, as they hold, by the solver's own measure ([`penetration`]) at all, a bit each. Where
    /// the entry's own tick solves a strand at all (Desktop-High's band, interval 2), [`Self::deepest_first`]
    /// puts each such strand on it; where it solves none (intervals 4 and 8: Desktop-Low, and Desktop-High
    /// past 12 m), such a strand is drawn as the animation put it on the entry's frame, as under J1, and this
    /// takes it on the next. On each later tick of the entry's spread this takes any the animation moves
    /// into the shirt, so none waits for its own tick. Any span past the entry's frame counts (the entry's
    /// own frame holds exactly [`CUT`]), and the entry's own frame with `entry_frame`: a split chain's, whose
    /// strands on its second tick would otherwise be drawn through the shirt on the cut's frame (M6 J1c).
    /// Nothing is measured past the window. `depths`, the ranking's of this update where it ranked, stands
    /// for measuring each strand again (M6 J1d): the same strand, pose, garment and arms, as it holds.
    ///
    /// A strand it takes keeps its cut (M6 J1c): the window turns it out at once, cheaply, and on its own
    /// tick it solves as across the cut from what it held before the window, landing where a whole solve
    /// across the cut would, so a window takes no strand's cut search off its tick.
    fn lying_in(
        &mut self,
        pose: &CharacterPose,
        chest_from_model: Affine3A,
        due: u32,
        entry_frame: bool,
        depths: Option<&[f32; 32]>,
        bounded: bool,
    ) -> u32 {
        let current_limbs = LimbBins::new(&self.posed_limbs, bounded);
        let mut lying = 0;
        for (index, strand) in self.strands.iter().enumerate() {
            let part = Self::strand_part(index);
            let since = self.pending[part];
            if due & 1 << part != 0 || since < CUT || (since == CUT && !entry_frame) {
                continue;
            }
            let deep = match depths {
                Some(depths) => depths[index],
                None => {
                    let built = &mut self.built[index];
                    if build(built, strand, pose.model(), chest_from_model, bounded, &mut self.measures)
                        .is_some()
                    {
                        let held = strand.relief.rotation;
                        self.around.now.ask(&built.probes, &mut self.who, held, &mut self.measures);
                        penetration(
                            held,
                            &mut self.garment,
                            &current_limbs,
                            (&self.around.now, &self.who),
                            &built.probes,
                            &mut self.measures,
                        )
                    } else {
                        0.0
                    }
                }
            };
            if deep > 0.0 {
                lying |= 1 << index;
            }
        }
        lying
    }

    /// Poses the garment over `elapsed` ticks, in the chest's frame: the underarm's relief, the shirt
    /// and the arms where they stand and as forecast ahead, and the envelopes' bounds, whose axes
    /// refit as parts of their own. Where it posed them before becomes what the forecast and the
    /// residual measure motion from.
    fn pose_garment(&mut self, pose: &mut CharacterPose, chest_from_model: Affine3A, elapsed: Option<f32>) {
        if let Some(underarm) = &self.underarm {
            underarm.clear(pose);
        }
        let forecast = elapsed
            .filter(|&dt| self.has_history && dt > 0.0 && dt < FORECAST_TICKS)
            .map_or(0.0, |dt| LOOKAHEAD_TICKS / dt.max(0.125) * ((FORECAST_TICKS - dt) * 0.5).min(1.0));
        self.forecast = forecast;
        let predict = |now: Vec3, before: Vec3| now + ((now - before) * forecast).clamp_length_max(0.07);
        std::mem::swap(&mut self.previous_shirt, &mut self.posed_shirt);
        std::mem::swap(&mut self.previous_limbs, &mut self.posed_limbs);
        for (out, &point) in self.posed_shirt.iter_mut().zip(&self.shirt) {
            *out = chest_from_model.transform_point3(point.model(pose.model()));
        }
        for morph in &self.shirt_morphs {
            let weight = pose.weights()[morph.target];
            if weight == 0.0 {
                continue;
            }
            let mut offset = Vec3::ZERO;
            for (part, local) in self.shirt[morph.shirt_point].parts.iter().zip(morph.joint_offsets) {
                if part.weight > 0.0 {
                    offset += pose.model()[part.joint].transform_vector3(local) * part.weight;
                }
            }
            self.posed_shirt[morph.shirt_point] += chest_from_model.transform_vector3(offset) * weight;
        }
        if let Some(underarm) = &mut self.underarm {
            underarm.solve(pose, chest_from_model, &self.shirt, &mut self.posed_shirt, elapsed);
        }
        if !self.has_history {
            self.garment.forget_reads();
            self.ahead_garment.forget_reads();
        }
        self.garment.bound(&self.posed_shirt);
        if forecast > 0.0 {
            let ahead =
                self.posed_shirt.iter().zip(&self.previous_shirt).map(|(&now, &before)| predict(now, before));
            self.ahead_garment.bound_from(ahead);
        }
        for (out, limb) in self.posed_limbs.iter_mut().zip(&self.limbs) {
            let transform = chest_from_model * pose.model()[limb.joint];
            *out = Placed {
                start: transform.transform_point3(limb.offset),
                axis: transform.transform_vector3(limb.tail - limb.offset),
                radius: limb.radius * transform.matrix3.x_axis.length(),
            };
        }
        if forecast > 0.0 {
            for ((ahead, now), before) in
                self.ahead_limbs.iter_mut().zip(&self.posed_limbs).zip(&self.previous_limbs)
            {
                let start = predict(now.start, before.start);
                let end = predict(now.start + now.axis, before.start + before.axis);
                let axis =
                    (end - start).try_normalize().map_or(now.axis, |direction| direction * now.axis.length());
                *ahead = Placed { start, axis, radius: now.radius };
            }
        }
        self.has_history = true;
    }
}

/// A strand's pivots in the chest's frame, root to tail: its joints, then a cut tail's point.
fn strand_pivots(
    strand: &Strand,
    model: &[Affine3A],
    chest_from_model: Affine3A,
) -> impl Iterator<Item = Vec3> {
    let last = *strand.joints.last().expect("has a joint");
    let tip = strand.tip.map(|tip| chest_from_model.transform_point3(model[last].transform_point3(tip)));
    strand
        .joints
        .iter()
        .map(move |&joint| chest_from_model.transform_point3(model[joint].translation.into()))
        .chain(tip)
}

/// Fills `probes` with a strand's, in the chest's frame: its samples, and six along each link between
/// its pivots. Says which way it runs, root to tail, or `None` where it has no length.
fn strand_probes(
    strand: &Strand,
    model: &[Affine3A],
    chest_from_model: Affine3A,
    probes: &mut Vec<Probe>,
) -> Option<Vec3> {
    let root = strand_pivots(strand, model, chest_from_model).next().expect("a strand has a joint");
    let end = strand_pivots(strand, model, chest_from_model).last().expect("a strand has a joint");
    let along = (end - root).try_normalize()?;
    probes.clear();
    probes.extend(strand.samples.iter().map(|p| p.split(model, chest_from_model, root, &strand.joints)));
    let pivots = || strand_pivots(strand, model, chest_from_model);
    for (a, b) in pivots().zip(pivots().skip(1)) {
        for sample in 1..=6 {
            let at = a.lerp(b, sample as f32 / 6.0);
            probes.push(Probe { fixed: root, rotating: at - root, radius: LINK_RADIUS });
        }
    }
    Some(along)
}

/// Gives the strands in `cut` (a bit each) the ticks they hold among them, by `depths` deepest first,
/// and in their ticks' order where as deep, as [`Clearance::deepest_first`] orders an entry: the deepest
/// the first of those ticks, the next deepest the next, and so round the ticks in turn (M6 J1c), so the
/// strands lying in, whose searches across the cut cost most, take one a tick while there are ticks for
/// them. Of `due`, the strands due now, the strands given the tick due now stay due. With `through`, every
/// strand in `cut` lying in at all is due now besides, on that tick, past the spread's bound, where any is
/// due now: a strand through the shirt at the cut waits no frame where the entry's tick solves a strand
/// at all, and the entry's window takes it on the next tick where it doesn't (M6 J1b). Those all on the
/// tick due now, the clear ones, which cost little across a cut, take the ticks in their order.
fn deepest_first(ticks: &mut [u32], depths: &[f32], cut: u32, due: u32, through: bool) -> u32 {
    let mut members = [0; 32];
    let mut slots = [0; 32];
    let mut count = 0;
    for (strand, &tick) in ticks.iter().enumerate().filter(|&(strand, _)| cut & 1 << strand != 0) {
        members[count] = strand;
        slots[count] = tick;
        count += 1;
    }
    let (members, slots) = (&mut members[..count], &mut slots[..count]);
    let solving = due & cut != 0;
    slots.sort_unstable();
    if !(through && solving) {
        in_turn(slots);
    }
    members.sort_by(|&a, &b| depths[b].total_cmp(&depths[a]).then(ticks[a].cmp(&ticks[b])));
    let now = slots.first().copied().unwrap_or_default();
    let mut after = due & !cut;
    for (&strand, &slot) in members.iter().zip(slots.iter()) {
        let lying = through && solving && depths[strand] > 0.0;
        ticks[strand] = if lying { now } else { slot };
        if solving && ticks[strand] == now {
            after |= 1 << strand;
        }
    }
    after
}

/// Orders `slots`, sorted, so that each tick comes once in turn: the first of each tick, then the second
/// of each that has one, and so on (1, 1, 2, 2, 3 becomes 1, 2, 3, 1, 2).
fn in_turn(slots: &mut [u32]) {
    let mut turned = [0; 32];
    let mut taken = 0_u32;
    let mut count = 0;
    while count < slots.len() {
        let mut last = None;
        for (index, &slot) in slots.iter().enumerate() {
            if taken & 1 << index == 0 && last != Some(slot) {
                taken |= 1 << index;
                turned[count] = slot;
                count += 1;
                last = Some(slot);
            }
        }
    }
    slots.copy_from_slice(&turned[..slots.len()]);
}

/// A part's elapsed time if it's in `due`, taking its ticks pending: `None` if it holds.
fn take(
    pending: &mut [f64],
    due: u32,
    part: usize,
    elapsed: impl Fn(f64) -> Option<f32>,
) -> Option<Option<f32>> {
    (due & 1 << part != 0).then(|| elapsed(std::mem::take(&mut pending[part])))
}

/// Turns a strand's root `joint` by `relief`, which is in the chest's frame, and says whether it did.
fn write_relief(pose: &mut CharacterPose, chest: Frame, joint: usize, relief: Relief) -> bool {
    if relief.rotation == Quat::IDENTITY {
        return false;
    }
    let parent = pose.parent(joint).map_or(Quat::IDENTITY, |p| Frame::of(&pose.model()[p]).rotation);
    let chest_to_parent = parent.inverse() * chest.rotation;
    let offset = chest_to_parent * relief.rotation * chest_to_parent.inverse();
    let local = &mut pose.locals_mut()[joint].rotation;
    *local = (offset * *local).normalize();
    true
}

/// Keep samples along the full strand, including its edges, without carrying thousands of
/// seam-duplicated vertices into the frame loop.
fn spread(candidates: &[(Vec3, Point)], spacing: f32) -> Vec<Point> {
    let mut result = Vec::new();
    let mut gaps = vec![f32::INFINITY; candidates.len()];
    let Some((mut next, _)) = candidates.iter().enumerate().min_by(|(_, a), (_, b)| a.0.y.total_cmp(&b.0.y))
    else {
        return result;
    };
    while result.len() < 100 {
        let (at, point) = candidates[next];
        result.push(point);
        for ((other, _), gap) in candidates.iter().zip(&mut gaps) {
            *gap = (*gap).min(at.distance_squared(*other));
        }
        let (farthest, &gap) =
            gaps.iter().enumerate().max_by(|(_, a), (_, b)| a.total_cmp(b)).expect("one point");
        if gap < spacing.powi(2) {
            break;
        }
        next = farthest;
    }
    result
}

/// The largest probe is a sample along a link. Skin samples are points.
const LINK_RADIUS: f32 = 0.002;

/// Project each arm capsule onto three short rows. Intersecting the rows rejects distant
/// limbs before projecting a probe onto any of their axes. The end bins extend to infinity.
struct LimbBins<'a> {
    limbs: &'a [Placed],
    rows: Option<[[u16; 32]; 3]>,
}

impl<'a> LimbBins<'a> {
    // Cover a metre around the chest in 1/32 m steps. Clamping only adds candidates.
    fn cell(x: f32) -> usize {
        (((x + 0.5) * 32.0) as u32).min(31) as usize
    }

    fn new(limbs: &'a [Placed], bounded: bool) -> Self {
        if !bounded {
            return Self { limbs, rows: None };
        }
        let mut rows = [[0; 32]; 3];
        for (i, limb) in limbs.iter().take(u16::BITS as usize).enumerate() {
            let reach = limb.radius + LINK_RADIUS + LIMB_GAP;
            let start = limb.start;
            // The clamped projection in nearest() stays between these rounded endpoints.
            let end = start + limb.axis;
            for (axis, row) in rows.iter_mut().enumerate() {
                let lo = Self::cell(start[axis].min(end[axis]) - reach);
                let hi = Self::cell(start[axis].max(end[axis]) + reach);
                for slot in &mut row[lo..=hi] {
                    *slot |= 1 << i;
                }
            }
        }
        Self { limbs, rows: Some(rows) }
    }

    fn depth(
        &self,
        point: Vec3,
        radius: f32,
        reachable: Option<u32>,
        measures: &mut ClearanceMeasures,
    ) -> f32 {
        let mut depth = 0.0_f32;
        let mut test = |limb: &Placed| {
            measures.limb_tests += 1;
            let reach = limb.radius + radius + LIMB_GAP;
            let delta = point - limb.nearest(point);
            if delta.length_squared() < reach * reach {
                depth = depth.max(reach - delta.length());
            }
        };
        // Full searches test every limb. A probe larger than the bins allow
        // still uses its reach mask, but must skip the spatial cull.
        let Some(rows) = self.rows.as_ref().filter(|_| radius <= LINK_RADIUS) else {
            for (arm, limb) in self.limbs.iter().enumerate() {
                if reachable.is_none_or(|mask| mask & 1 << arm != 0) {
                    test(limb);
                }
            }
            return depth;
        };
        let mut mask = rows[0][Self::cell(point.x)]
            & rows[1][Self::cell(point.y)]
            & rows[2][Self::cell(point.z)]
            & reachable.unwrap_or(u32::MAX) as u16;
        while mask != 0 {
            test(&self.limbs[mask.trailing_zeros() as usize]);
            mask &= mask - 1;
        }
        // Reach masks cover at most 32 limbs. Larger rigs use the z rejection alone here.
        for (arm, limb) in self.limbs.iter().enumerate().skip(u16::BITS as usize) {
            if reachable.is_some_and(|mask| mask & 1 << arm == 0) {
                continue;
            }
            let a = limb.start.z;
            let b = a + limb.axis.z;
            if (point.z - a.max(b)).max(a.min(b) - point.z) < limb.radius + radius + LIMB_GAP {
                test(limb);
            }
        }
        depth
    }
}

/// How far past an arm's radius and a probe's a probe still counts as lying in the arm, in meters.
const LIMB_GAP: f32 = 0.003;
/// What [`reach_masks`] widens a solve's turn limit by, as a share of it and in degrees, and the reach it
/// tests by, in meters: past any rounding in a turn, a point or a distance, so an arm it leaves out fails
/// [`depth_of`]'s test by more than rounding could ever move it.
const REACH_TURN_SLACK: f32 = 1e-3;
const REACH_TURN_DEGREES: f32 = 0.05;
const REACH_SLACK: f32 = 1e-3;

/// Builds `strand`'s probes into `built` ([`strand_probes`]) unless this update built them and `reuse` says
/// to read them again. Says which way it runs, or `None` where it has no length.
fn build(
    built: &mut Built,
    strand: &Strand,
    model: &[Affine3A],
    chest_from_model: Affine3A,
    reuse: bool,
    measures: &mut ClearanceMeasures,
) -> Option<Vec3> {
    if !(reuse && built.fresh) {
        measures.probe_builds += 1;
        built.along = strand_probes(strand, model, chest_from_model, &mut built.probes);
        built.fresh = true;
    }
    built.along
}

/// How deep `probes` lie in `garment`, `limbs` and whom `others` has each of them come to, turned by
/// `rotation`: the deepest and the root mean square over them, added. The solver's own measure, read whole.
fn penetration(
    rotation: Quat,
    garment: &mut Garment,
    limbs: &LimbBins<'_>,
    others: (&Shapes, &[u16]),
    probes: &[Probe],
    measures: &mut ClearanceMeasures,
) -> f32 {
    depth_of(rotation, garment, limbs, others, (probes, None), measures, None::<fn(f32) -> bool>)
        .expect("a whole read is never stopped")
}

/// [`penetration`], each probe tested only against the arms `masks` gives it where it gives any, and with
/// `stop`, stopped as soon as `stop` says of the depth so far, `None`. The depth so far is never more than
/// the whole read's: each term is a running greatest or a running sum of squares of depths that are never
/// negative, and rounding to nearest keeps every step after it (the sum, the mean, the root, the add) in
/// order. So a measure that would lose at what it has read so far loses at all of it (M6 J1d).
fn depth_of(
    rotation: Quat,
    garment: &mut Garment,
    limbs: &LimbBins<'_>,
    others: (&Shapes, &[u16]),
    (probes, masks): (&[Probe], Option<&[u32]>),
    measures: &mut ClearanceMeasures,
    stop: Option<impl Fn(f32) -> bool>,
) -> Option<f32> {
    if probes.is_empty() {
        return Some(0.0);
    }
    if stop.as_ref().is_some_and(|stop| stop(0.0)) {
        return None;
    }
    measures.depth_reads += 1;
    let count = probes.len() as f32;
    let mut worst = 0.0_f32;
    let mut sum = 0.0;
    for (index, probe) in probes.iter().enumerate() {
        let point = probe.fixed + rotation * probe.rotating;
        measures.probe_reads += 1;
        let deep = garment.depth(point, probe.radius, measures).max(limbs.depth(
            point,
            probe.radius,
            masks.map(|masks| masks[index]),
            measures,
        ));
        let deep = match others {
            (shapes, who) if !shapes.is_empty() => {
                deep.max(shapes.depth(who[index], point, probe.radius, measures))
            }
            _ => deep,
        };
        worst = worst.max(deep);
        sum += deep * deep;
        if deep > 0.0
            && let Some(stop) = &stop
            && stop(worst + (sum / count).sqrt())
        {
            return None;
        }
    }
    Some(worst + (sum / count).sqrt())
}

/// Per probe of `probes`, the arms of `limbs` (at most 32) that a turn of the strand within `turn` radians
/// of `previous` can bring within [`depth_of`]'s reach of it, a bit each. A turn of θ moves a probe at most
/// θ times its distance from the strand's root, and a point that far moves its distance from an arm no
/// further, so an arm left out lies past the reach of every turn the solve can measure (M6 J1d).
///
/// Each probe's test against each arm counts in [`ClearanceMeasures::limb_tests`], as a read's does.
fn reach_masks(
    masks: &mut Vec<u32>,
    probes: &[Probe],
    limbs: &[Placed],
    previous: Quat,
    turn: f32,
    measures: &mut ClearanceMeasures,
) {
    measures.limb_tests += u32::try_from(probes.len() * limbs.len()).unwrap_or(u32::MAX);
    masks.clear();
    masks.extend(probes.iter().map(|probe| {
        let point = probe.fixed + previous * probe.rotating;
        let moved = turn * probe.rotating.length() + REACH_SLACK;
        limbs.iter().enumerate().fold(0, |mask, (arm, limb)| {
            let reach = limb.radius + probe.radius + LIMB_GAP + moved;
            if point.distance_squared(limb.nearest(point)) <= reach * reach { mask | 1 << arm } else { mask }
        })
    }));
}

/// The most a strand's solve turns it from what it held, in degrees ([`choose`]).
fn turn_limit(since: Since) -> f32 {
    let limit = match since {
        Since::Ticks(dt) => dt.min(2.0) * MAX_TURN_PER_TICK,
        Since::Cut | Since::Window(_) => CUT_TURN,
    };
    // A negative limit would turn the other way by its size while the arms' reach shrank (`reach_masks`);
    // `SpringBones` never gives one, as its ticks never run back.
    debug_assert!(limit >= 0.0, "a turn limit of {limit} from {since:?}");
    limit
}

/// A rotation's bits, which tell a -0 from a 0.
fn bits(rotation: Quat) -> [u32; 4] {
    rotation.to_array().map(f32::to_bits)
}

/// Whether two poses are the same, bit for bit: their locals, their joints in the model and their weights.
fn same_pose(a: &CharacterPose, b: &CharacterPose) -> bool {
    let vector = |v: Vec3| v.to_array().map(f32::to_bits);
    a.locals().len() == b.locals().len()
        && a.locals().iter().zip(b.locals()).all(|(a, b)| {
            (vector(a.translation), bits(a.rotation), vector(a.scale))
                == (vector(b.translation), bits(b.rotation), vector(b.scale))
        })
        && a.model().len() == b.model().len()
        && a.model()
            .iter()
            .zip(b.model())
            .all(|(a, b)| a.to_cols_array().map(f32::to_bits) == b.to_cols_array().map(f32::to_bits))
        && a.weights()
            .iter()
            .map(|weight| weight.to_bits())
            .eq(b.weights().iter().map(|weight| weight.to_bits()))
}

fn degrees_between(a: Quat, b: Quat) -> f32 {
    let relative = a.conjugate() * b;
    let sine = Vec3::new(relative.x, relative.y, relative.z).length();
    2.0 * sine.atan2(relative.w.abs()).to_degrees()
}

fn limited_turn(from: Quat, to: Quat, degrees: f32) -> Quat {
    let delta = degrees_between(from, to);
    if delta <= degrees { to } else { from.slerp(to, degrees / delta).normalize() }
}

/// Whether a turn loses by the depths it has read so far, now and ahead (M6 J1d): [`choose`]'s bound on a
/// measure, `None` to measure it whole.
type Loses<'a> = Option<&'a dyn Fn(f32, f32) -> bool>;

/// The most steps straight out of somebody in a solve ([`Shapes::way_out`]), and then the turns all round, in degrees. What they
/// leave is for the next solve.
const WAYS_OUT: usize = 4;
const SMALL_TURNS: [f32; 2] = [4.0, 2.0];
/// How much deeper a strand has come into somebody than its solve left it, in metres, that solves before its tick
/// ([`Clearance::sooner`]).
const SOON: f32 = 0.001;
/// How deep a strand lies in somebody after its solve, in metres, that looks for a place past them ([`Lay::look_past`]), in how
/// many directions a solve of how many in all, and by which turns, in degrees.
const WEDGED: f32 = 0.004;
const LOOKS: usize = 2;
const LOOK_WAYS: u8 = 8;
const LOOK_TURNS: [f32; 7] = [4.0, 8.0, 12.0, 16.0, 20.0, 24.0, CUT_TURN];

/// How a strand lay as it last solved with somebody told.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Lay {
    /// The least and the most of its probes' places in the chest's space: everywhere for one that nobody was told of.
    about: [Vec3; 2],
    /// How deep the deepest of them was left in anybody, or 0 if it was still turning as far as it may.
    deep: f32,
    /// A turn that's clear of everything, past what it's wedged in, which it goes to whatever lies between.
    goes_to: Option<Quat>,
    /// Which way it last looked for one.
    looked: u8,
}

impl Default for Lay {
    fn default() -> Self {
        Self { about: [Vec3::NEG_INFINITY, Vec3::INFINITY], deep: 0.0, goes_to: None, looked: 0 }
    }
}

impl Lay {
    /// Notes how a strand's `probes` lie in `around` as it has just turned from `held` to `now`, by at most `limit` degrees.
    fn note(
        &mut self,
        probes: &[Probe],
        around: &Shapes,
        [held, now]: [Quat; 2],
        limit: f32,
        measures: &mut ClearanceMeasures,
    ) {
        let points = probes.iter().map(|probe| probe.fixed + now * probe.rotating);
        self.about = points.fold([Vec3::INFINITY, Vec3::NEG_INFINITY], |[low, high], point| {
            [low.min(point), high.max(point)]
        });
        self.goes_to = self.goes_to.filter(|&place| degrees_between(now, place) > 0.1);
        // One that turned as far as it may may have further to go.
        let is_on_its_way = degrees_between(now, held) > 0.99 * limit;
        self.deep = if is_on_its_way { 0.0 } else { around.deepest(probes, now, measures) };
    }

    /// For a strand wedged in somebody, as between them and her shirt: a place that `is_clear`, in the next few directions from
    /// where it hangs. No small turn leads there, or it would have gone.
    fn look_past(&mut self, along: Vec3, mut is_clear: impl FnMut(Quat) -> bool) {
        if self.deep <= WEDGED || self.goes_to.is_some() {
            return;
        }
        for _ in 0..LOOKS {
            // Three on, so that what's looked at next isn't beside what was just looked at.
            self.looked = (self.looked + 3) % LOOK_WAYS;
            let way = Quat::from_axis_angle(along, f32::from(self.looked) * TAU / f32::from(LOOK_WAYS));
            let way = way * along.any_orthonormal_vector();
            let mut turns = LOOK_TURNS.iter().map(|&degrees| Relief::rotation(along, way, degrees));
            self.goes_to = turns.find(|&turn| is_clear(turn));
            if self.goes_to.is_some() {
                break;
            }
        }
    }
}

/// A strand's relief from `previous` over `since`: the turn of least cost within its limit, by how deep each
/// turn measured leaves it (`depth`, the garment and arms now and as forecast) and how far it turns. `depth`
/// measures a turn whole when given no bound, or else stops and gives `None` as soon as the bound says the
/// turn loses at what it has read so far ([`depth_of`]).
///
/// `bounded` (M6 J1d) measures only what can win, and turns the strand bit for bit as the full search does:
/// - a turn it has measured in this solve isn't measured again (the hold, which is the release itself after
///   a reset; a direction the same as one before it; a step of the bisection that comes back to the release),
///   since its cost comes out the same and the best so far only falls;
/// - a turn whose least possible cost, that of lying nowhere at all, can't beat the best so far isn't
///   measured, and one is measured only until what it has read so far can't: the cost adds terms that never
///   fall as a depth grows, in the same order every time, so under rounding to nearest it is never below
///   its value at a lesser depth, and every win is by a strict `<`.
///
/// Where whoever she's told of may come to the strand, `way_out` says which turn more takes it straight out of them.
#[allow(clippy::too_many_arguments)]
fn choose(
    previous: Relief,
    since: Since,
    along: Vec3,
    side: f32,
    front: f32,
    route: Option<Vec3>,
    bounded: bool,
    mut depth: impl FnMut(Quat, Loses<'_>) -> Option<(f32, f32)>,
    way_out: Option<impl FnMut(Quat) -> Option<Quat>>,
) -> Relief {
    let elapsed = match since {
        Since::Cut => None,
        Since::Ticks(dt) | Since::Window(dt) => Some(dt),
    };
    let reach = matches!(since, Since::Window(_));
    // A window on the entry's own frame (a split chain's, M6 J1c) has no time behind it, but turns at a
    // cut's reach all the same.
    if elapsed == Some(0.0) && !reach {
        return previous;
    }
    let limit = turn_limit(since);
    let fade = elapsed.map_or(0.0, |dt| (-dt / RELEASE_HALF_LIFE).exp2());
    let decayed = Quat::IDENTITY.slerp(previous.rotation, fade).normalize();
    let release = if degrees_between(decayed, Quat::IDENTITY) < 0.02 { Quat::IDENTITY } else { decayed };
    let decayed = limited_turn(previous.rotation, release, limit);
    let (present, ahead) = depth(decayed, None).expect("a whole measure");
    let release_angle = degrees_between(decayed, Quat::IDENTITY);
    if present < CLEAR && ahead < 0.002 {
        if let Some(direction) = route
            && release_angle > 3.0
        {
            // Start following the free side while there is room. Waiting for another collision
            // to choose a direction can leave the sleeve between a strand and its escape path.
            let target = Relief::rotation(along, direction, release_angle);
            let rotation = limited_turn(previous.rotation, target, limit);
            let clear = |now: f32, ahead: f32| now < 0.003 && ahead < 0.003;
            let fails = |now: f32, ahead: f32| !clear(now, ahead);
            let measured = depth(rotation, bounded.then_some(&fails as &dyn Fn(f32, f32) -> bool));
            if measured.is_some_and(|(now, ahead)| clear(now, ahead)) {
                return Relief { direction, rotation };
            }
        }
        return Relief { rotation: decayed, ..previous };
    }
    let preferred = route.unwrap_or(Vec3::new(side * 0.65, 0.0, front));
    let tangent = (preferred - along * preferred.dot(along)).try_normalize();
    let lateral = 0.68 * (1.0 - along.x * along.x).max(0.0).sqrt();
    // What a turn costs apart from its depths: how far it turns from none and from what the strand held, and
    // how far it strays from the route.
    let turned = |q: Quat| {
        let route_cost = if route.is_some() {
            tangent.zip((q * along - along).try_normalize()).map_or(0.0, |(preferred, actual)| {
                14.0 * (1.0 - preferred.dot(actual)) + 82.0 * (lateral - side * actual.x).max(0.0)
            })
        } else {
            0.0
        };
        (degrees_between(q, Quat::IDENTITY), degrees_between(q, previous.rotation), route_cost)
    };
    let cost = |(from_none, from_held, route_cost): (f32, f32, f32), present: f32, ahead: f32| {
        present * 2500.0 + ahead * 700.0 + from_none + from_held * 0.6 + route_cost
    };
    let mut best = Relief { rotation: decayed, ..previous };
    let mut best_cost = cost(turned(decayed), present, ahead);
    let mut best_depths = (present, ahead);
    // After a reset the strand holds no turn and releases to none: the hold is the release.
    if !(bounded && bits(previous.rotation) == bits(decayed)) {
        let held = turned(previous.rotation);
        let loses = |present: f32, ahead: f32| cost(held, present, ahead) >= best_cost;
        let measured = depth(previous.rotation, bounded.then_some(&loses as &dyn Fn(f32, f32) -> bool));
        if let Some((held_present, held_ahead)) = measured {
            let hold_cost = cost(held, held_present, held_ahead);
            if hold_cost < best_cost {
                best = previous;
                best_cost = hold_cost;
                best_depths = (held_present, held_ahead);
            }
        }
    }
    let previous_angle = degrees_between(previous.rotation, Quat::IDENTITY);
    let wanted = (previous_angle + (present + ahead * 0.6) * 600.0 + 7.0).clamp(8.0, CUT_TURN);
    let heading = if previous.direction == Vec3::ZERO { preferred } else { previous.direction };
    let opposite = Vec3::new(side, 0.0, -front);
    let directions = [heading, preferred, Vec3::Z * front, Vec3::X * side, opposite, Vec3::NEG_Z * front];
    let mut try_turn = |direction: Vec3, target| {
        let q = limited_turn(previous.rotation, target, limit);
        let bias = 1.6 * (1.0 - preferred.normalize().dot(direction.normalize()));
        let terms = turned(q);
        let best_cost_now = best_cost;
        let loses = |present: f32, ahead: f32| cost(terms, present, ahead) + bias >= best_cost_now;
        let measured = depth(q, bounded.then_some(&loses as &dyn Fn(f32, f32) -> bool));
        if let Some((present, ahead)) = measured {
            let score = cost(terms, present, ahead) + bias;
            if score < best_cost {
                best_cost = score;
                best_depths = (present, ahead);
                best = Relief { direction, rotation: q };
            }
        }
    };
    for (index, &direction) in directions.iter().enumerate() {
        // A direction the same as one before it (the heading is the preferred one until a strand first turns)
        // turns to the same turns at the same bias.
        let heading_bits = |direction: Vec3| direction.to_array().map(f32::to_bits);
        if bounded
            && directions[..index].iter().any(|&before| heading_bits(before) == heading_bits(direction))
        {
            continue;
        }
        if elapsed.is_none() {
            // A cut can start with the strand already on the wrong side. Check intermediate
            // turns too, since the furthest turn may hit the other side of the sleeve.
            for degrees in [4.0, 8.0, 12.0, 16.0, 20.0, 24.0, CUT_TURN] {
                try_turn(direction, Relief::rotation(along, direction, degrees));
            }
        } else {
            try_turn(direction, Relief::rotation(along, direction, wanted));
        }
    }
    if let Some(direction) = route
        && previous_angle > 3.0
    {
        try_turn(direction, Relief::rotation(along, direction, previous_angle));
    }
    // A change of contact side can follow the edge of the garment. Turning the old
    // correction's axis keeps its outward extent while changing the escape direction.
    if previous_angle > 2.0 {
        for sign in [-1.0, 1.0] {
            let around = Quat::from_axis_angle(along, (25.0_f32 * sign).to_radians());
            let direction = around * heading;
            try_turn(direction, around * previous.rotation * around.inverse());
        }
    }
    // Whoever she's told of may come from anywhere, and the directions above are few and their turns large. So where the best of
    // them leaves a strand lying in, it goes straight out of whoever it's in, and then by small turns all round: between somebody
    // and her own shirt, straight out of one is into the other. It owes nothing to its route there. Staying where it hangs is free
    // of that, so a strand would sooner lie in by a centimetre than turn at all.
    let way_out = way_out.filter(|_| best_depths.0 > CLEAR);
    let is_out_of_way = way_out.is_some();
    let turned = |q: Quat| {
        let (from_none, from_held, route_cost) = turned(q);
        (from_none, from_held, if is_out_of_way { 0.0 } else { route_cost })
    };
    if let Some(mut way_out) = way_out {
        best_cost = cost(turned(best.rotation), best_depths.0, best_depths.1);
        // The place it hangs in was weighed with its route's cost too, and may be clear: then it stays. Where it's the best already
        // it costs the same again.
        if !(bounded && bits(previous.rotation) == bits(best.rotation)) {
            let held = turned(previous.rotation);
            let loses = |present: f32, ahead: f32| cost(held, present, ahead) >= best_cost;
            let measured = depth(previous.rotation, bounded.then_some(&loses as &dyn Fn(f32, f32) -> bool));
            if let Some((present, ahead)) = measured
                && cost(held, present, ahead) < best_cost
            {
                (best_cost, best_depths, best) = (cost(held, present, ahead), (present, ahead), previous);
            }
        }
        let mut try_out = |turn: Quat, best: &mut Relief| {
            let q = limited_turn(previous.rotation, (turn * best.rotation).normalize(), limit);
            let terms = turned(q);
            let loses = |present: f32, ahead: f32| cost(terms, present, ahead) >= best_cost;
            let measured = depth(q, bounded.then_some(&loses as &dyn Fn(f32, f32) -> bool));
            let (present, ahead) = measured.filter(|&(present, ahead)| !loses(present, ahead))?;
            best_cost = cost(terms, present, ahead);
            *best = Relief { rotation: q, ..*best };
            Some(present)
        };
        let mut present = best_depths.0;
        for _ in 0..WAYS_OUT {
            let Some(lies) = way_out(best.rotation).and_then(|turn| try_out(turn, &mut best)) else { break };
            present = lies;
        }
        let side = along.any_orthonormal_vector();
        for degrees in SMALL_TURNS {
            for way in 0..8 {
                if present <= CLEAR {
                    break;
                }
                let axis = Quat::from_axis_angle(along, way as f32 * TAU / 8.0) * side;
                let turn = Quat::from_axis_angle(axis, degrees.to_radians());
                present = try_out(turn, &mut best).unwrap_or(present);
            }
        }
    }
    let strong = best;
    let release = Relief { rotation: decayed, ..previous };
    let mut fraction = 0.5;
    for _ in 0..3 {
        let candidate = release.rotation.slerp(strong.rotation, fraction).normalize();
        let terms = turned(candidate);
        // The release itself costs what it did, never less than the best.
        let measured = if bounded && bits(candidate) == bits(decayed) {
            None
        } else {
            let loses = |present: f32, ahead: f32| cost(terms, present, ahead) >= best_cost;
            depth(candidate, bounded.then_some(&loses as &dyn Fn(f32, f32) -> bool))
        };
        match measured.map(|(present, ahead)| cost(terms, present, ahead)) {
            Some(score) if score < best_cost => {
                best_cost = score;
                best = Relief { rotation: candidate, ..strong };
                fraction *= 0.5;
            }
            _ => fraction = (fraction + 1.0) * 0.5,
        }
    }
    best.rotation = limited_turn(previous.rotation, best.rotation, limit);
    best
}

#[cfg(test)]
mod tests {
    use super::super::HeroineClearance;
    use super::*;

    mod others;

    const NOBODY: (&Shapes, &[u16]) = (&Shapes::NOBODY, &[]);

    /// A solve with nobody told.
    #[allow(clippy::too_many_arguments)]
    fn choose(
        previous: Relief,
        since: Since,
        along: Vec3,
        side: f32,
        front: f32,
        route: Option<Vec3>,
        bounded: bool,
        depth: impl FnMut(Quat, Loses<'_>) -> Option<(f32, f32)>,
    ) -> Relief {
        let way_out = None::<fn(Quat) -> Option<Quat>>;
        super::choose(previous, since, along, side, front, route, bounded, depth, way_out)
    }

    use crate::{Joint, JointTransform, Skeleton, SpringBones, SpringFrame, SpringPace, SpringQuality};
    use sapphire_assets::rig::{CharacterRig, Spring, SpringJoint, SpringTip};

    #[test]
    fn a_limb_keeps_the_same_contacts_right_up_to_either_end() {
        let mut garment = Garment::new(&[], &[]);
        garment.bound(&[]);
        for (start, axis) in [(0.0_f32, 0.0_f32), (-0.1, 0.37), (0.27, -0.37)] {
            let limb = Placed { start: Vec3::Z * start, axis: Vec3::Z * axis, radius: 0.03 };
            let reach = limb.radius + 0.003;
            let end = start + axis;
            for edge in [start.min(end) - reach, start.max(end) + reach] {
                for z in [edge.next_down(), edge, edge.next_up()] {
                    let point = Vec3::Z * z;
                    let probe = Probe { fixed: point, rotating: Vec3::ZERO, radius: 0.0 };
                    let depth = (reach - point.distance(limb.nearest(point))).max(0.0);
                    let actual = penetration(
                        Quat::IDENTITY,
                        &mut garment,
                        &LimbBins::new(&[limb], true),
                        NOBODY,
                        &[probe],
                        &mut ClearanceMeasures::default(),
                    );
                    assert_eq!(actual, depth + (depth * depth).sqrt(), "{limb:?} at {z}");
                }
            }
        }
    }

    #[test]
    fn limb_bins_keep_link_contacts_across_cell_boundaries_and_beyond_the_mask() {
        for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
            let mut limbs = [Placed::default(); u16::BITS as usize + 1];
            let last = limbs.len() - 1;
            // Only the extra link radius reaches the next cell at 0.125.
            limbs[last - 1] = Placed { start: axis * 0.121, axis: -axis * 1.5, radius: 0.0 };
            limbs[last].start = axis * 2.0;
            let bins = LimbBins::new(&limbs, true);
            for p in [0.125, -1.38, 2.0] {
                let point = axis * p;
                let expected = limbs
                    .iter()
                    .map(|limb| LINK_RADIUS + LIMB_GAP - point.distance(limb.nearest(point)))
                    .fold(0.0, f32::max);
                assert!(expected > 0.0);
                assert_eq!(bins.depth(point, LINK_RADIUS, None, &mut ClearanceMeasures::default()), expected);
            }
        }
    }

    #[test]
    fn garment_probe_sees_a_link_crossing_between_clear_ends() {
        let vertices = [
            [-1.0, -1.0, -1.0],
            [1.0, -1.0, -1.0],
            [-1.0, 1.0, -1.0],
            [1.0, 1.0, -1.0],
            [-1.0, -1.0, 1.0],
            [1.0, -1.0, 1.0],
            [-1.0, 1.0, 1.0],
            [1.0, 1.0, 1.0],
        ]
        .map(|p| Vec3::from_array(p) * 0.06);
        let triangles = [
            [0, 2, 1],
            [1, 2, 3],
            [4, 5, 6],
            [5, 7, 6],
            [0, 4, 2],
            [2, 4, 6],
            [1, 3, 5],
            [3, 7, 5],
            [0, 1, 4],
            [1, 5, 4],
            [2, 6, 3],
            [3, 6, 7],
        ];
        let mut garment = Garment::new(&vertices, &triangles);
        garment.refit(&vertices);
        let a = Vec3::NEG_X * 0.12;
        let b = Vec3::X * 0.12;
        assert_eq!(garment.depth(a, 0.0, &mut ClearanceMeasures::default()), 0.0);
        assert_eq!(garment.depth(b, 0.0, &mut ClearanceMeasures::default()), 0.0);
        assert!(garment.depth(a.lerp(b, 0.5), 0.0, &mut ClearanceMeasures::default()) > 0.05);
        assert_eq!(garment.depth(Vec3::Y * 0.12, 0.0, &mut ClearanceMeasures::default()), 0.0);
    }

    #[test]
    fn a_whole_refit_of_an_empty_garment_leaves_no_tiles_ready() {
        let mut garment = Garment::new(&[], &[]);
        garment.bound(&[]);
        garment.refit_axis(0, true);
        assert_eq!(garment.tiles[0], [0; TILES]);
        assert_eq!(garment.cell(0, 0, 0), Interval::EMPTY);
    }

    #[test]
    fn continuing_motion_reads_the_new_pose_even_before_a_pending_axis_refits() {
        let (_, mut old) = twelve_strands();
        old.has_history = true;
        let triangle = [Vec3::new(-0.1, -0.1, 0.0), Vec3::new(0.1, -0.1, 0.0), Vec3::Y * 0.1];
        let mid = cell_index(0.0);
        for reused in [false, true] {
            let (_, mut next) = twelve_strands();
            next.garment = Garment::new(&triangle, &[[0, 1, 2]]);
            if reused {
                next.garment.refit(&triangle);
                assert_eq!(next.garment.cell(2, mid, mid).lo, 0.0);
                next.reset();
            }
            next.continue_from(&old);
            assert!(next.has_history);
            next.garment.bound(&triangle.map(|p| p + Vec3::Z * 0.03));
            assert_eq!(next.garment.cell(2, mid, mid).lo, 0.03);

            // An interval change can force a starved strand before the last axis is due.
            next.garment.bound(&triangle.map(|p| p + Vec3::Z * 0.06));
            next.garment.refit_axis(0, false);
            next.garment.refit_axis(1, false);
            assert_eq!(next.garment.cell(2, mid, mid).lo, 0.06);
        }
    }

    // A triangle covering every cell, so even an extra tile shows up in the grid.
    const FULL_GRID: [Vec3; 3] =
        [Vec3::new(-2.0, -2.0, 0.1), Vec3::new(4.0, -2.0, 0.1), Vec3::new(-2.0, 4.0, 0.1)];

    #[test]
    fn a_refit_rasters_exactly_the_tiles_read_even_across_gaps() {
        let mut garment = Garment::new(&FULL_GRID, &[[0, 1, 2]]);
        garment.bound(&FULL_GRID);
        let mut read = [0; TILES];
        read[0..2].fill(u16::MAX);
        read[2..5].fill(0b1100_0111_1110_0011);
        read[5..7].fill(u16::MAX);
        read[TILES - 1] = 1 << (TILES - 1);
        garment.read[2] = read;
        garment.refit_axis(2, false);
        assert_eq!(garment.read[2], [0; TILES]);
        assert_eq!(garment.tiles[2], read);
        for (i, &cell) in garment.grids[2].iter().enumerate() {
            let covered = read[i / GRID / TILE] & (1 << (i % GRID / TILE)) != 0;
            assert_eq!(cell, if covered { Interval { lo: 0.1, hi: 0.1 } } else { Interval::EMPTY });
        }
    }

    #[test]
    fn a_clipped_triangle_at_the_last_cell_only_writes_its_live_lanes() {
        for width in 1..4 {
            let mut grid = vec![Interval::EMPTY; GRID * GRID];
            cover(&mut grid, 2, FULL_GRID, ((GRID - width, GRID - 1), (GRID - 1, GRID - 1)));
            let (empty, written) = grid.split_at(grid.len() - width);
            assert!(empty.iter().all(|&cell| cell == Interval::EMPTY));
            assert!(written.iter().all(|&cell| cell == Interval { lo: 0.1, hi: 0.1 }));
        }
    }

    /// An axis rasters by tiles as they're read, or whole as it refits, and either way must leave every
    /// cell as a raster of every triangle over the whole grid does, through refits that move it.
    #[test]
    fn a_garment_rastered_by_tiles_as_read_matches_one_rastered_whole() {
        let mut seed = 0x9e37_79b9_u32;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as f32 / u32::MAX as f32
        };
        let random_point = |random: &mut dyn FnMut() -> f32| {
            Vec3::new(random(), random(), random()) * 0.6 - Vec3::splat(0.3)
        };
        let rest: Vec<_> = (0..240).map(|_| random_point(&mut random)).collect();
        let triangles: Vec<_> = (0..300).map(|_| [0; 3].map(|_| (random() * 239.99) as usize)).collect();
        let whole = |vertices: &[Vec3], triangles: &[[usize; 3]], axis: usize| {
            let mut grid = vec![Interval::EMPTY; GRID * GRID];
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            let coordinate = |i: usize| (i as f32 + 0.5) * CELL - HALF;
            for triangle in triangles {
                let [a, b, c] = triangle.map(|i| vertices[i]);
                let (min, max) = (a.min(b).min(c), a.max(b).max(c));
                let (ab, ac) = (b - a, c - a);
                let area = ab[u] * ac[v] - ab[v] * ac[u];
                if area.abs() < 1.0e-9 {
                    continue;
                }
                let inverse = area.recip();
                for y in cell_index(min[v])..=cell_index(max[v]) {
                    let dy = coordinate(y) - a[v];
                    for x in cell_index(min[u])..=cell_index(max[u]) {
                        let dx = coordinate(x) - a[u];
                        let s = (dx * ac[v] - dy * ac[u]) * inverse;
                        let t = (ab[u] * dy - ab[v] * dx) * inverse;
                        if s >= 0.0 && t >= 0.0 && s + t <= 1.0 {
                            grid[y * GRID + x].add(a[axis] + s * ab[axis] + t * ac[axis]);
                        }
                    }
                }
            }
            grid
        };
        // A vertex at a cell centre, another on the grid boundary and the third past it.
        // The negative winding gives two negative-zero barycentric weights at the first vertex.
        let mid = GRID / 2;
        let centre = CENTRES[mid];
        let edge = [
            Vec3::new(centre, centre, -0.0),
            Vec3::new(centre, HALF, 1.0),
            Vec3::new(2.0 * HALF, centre, 1.0),
        ];
        let face = [[0, 1, 2]];
        let expected = whole(&edge, &face, 2);
        assert_eq!(expected[mid * GRID + mid].lo.to_bits(), (-0.0_f32).to_bits());
        let mut boundary = Garment::new(&edge, &face);
        boundary.refit(&edge);
        for (x, y) in [(mid, mid), (mid, GRID - 1), (GRID - 1, mid)] {
            let cell = boundary.cell(2, x, y);
            let want = expected[y * GRID + x];
            assert_eq!((cell.lo.to_bits(), cell.hi.to_bits()), (want.lo.to_bits(), want.hi.to_bits()));
        }

        let mut garment = Garment::new(&rest, &triangles);
        // The larger leaves must still visit tied faces in the original order.
        let mut original = triangles.clone();
        Node::layout(&mut original, 0, &mut Vec::new(), 8, |&t| {
            ((rest[t[0]] + rest[t[1]] + rest[t[2]]) / 3.0, t)
        });
        assert!(garment.triangles.iter().map(|face| face.indices.map(|i| i as usize)).eq(original));
        let mut vertices = rest.clone();
        for pose in 0..4 {
            if pose > 0 {
                vertices.iter_mut().for_each(|p| *p += random_point(&mut random) * 0.1);
            }
            // On first entry and a later cut, axis 2 is still pending at the fractional draw.
            let entry = pose == 0 || pose == 3;
            if entry {
                garment.forget_reads();
            }
            garment.bound(&vertices);
            for axis in 0..3 {
                if !entry || axis != 2 {
                    garment.refit_axis(axis, pose >= 2);
                }
                let expected = whole(&vertices, &triangles, axis);
                // Read a scattered few first, as the strands do, then every cell.
                for _ in 0..40 {
                    let (x, y) = ((random() * 127.99) as usize, (random() * 127.99) as usize);
                    let cell = garment.cell(axis, x, y);
                    let want = expected[y * GRID + x];
                    assert_eq!(
                        (cell.lo.to_bits(), cell.hi.to_bits()),
                        (want.lo.to_bits(), want.hi.to_bits())
                    );
                }
                if pose % 2 == 1 {
                    for y in 0..GRID {
                        for x in 0..GRID {
                            let (cell, want) = (garment.cell(axis, x, y), expected[y * GRID + x]);
                            assert_eq!(
                                (cell.lo.to_bits(), cell.hi.to_bits()),
                                (want.lo.to_bits(), want.hi.to_bits()),
                                "pose {pose} axis {axis} cell {x}, {y}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// A measure of a turn's depths, `depth`, read whole whatever bound it's given.
    fn whole(depth: impl Fn(Quat) -> (f32, f32)) -> impl FnMut(Quat, Loses<'_>) -> Option<(f32, f32)> {
        move |rotation, _| Some(depth(rotation))
    }

    /// A small generator for the property tests, the same on every run.
    struct Draws(u32);

    impl Draws {
        fn next(&mut self) -> u32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 17;
            self.0 ^= self.0 << 5;
            self.0
        }

        /// In `[0, 1)`.
        fn unit(&mut self) -> f32 {
            (self.next() >> 8) as f32 / (1 << 24) as f32
        }

        fn between(&mut self, low: f32, high: f32) -> f32 {
            low + (high - low) * self.unit()
        }

        fn vector(&mut self) -> Vec3 {
            Vec3::new(self.between(-1.0, 1.0), self.between(-1.0, 1.0), self.between(-1.0, 1.0))
        }
    }

    /// [`depth_of`]'s way of reading a measure, over depths `deep` gives each probe in turn: a running greatest
    /// plus the root of a running mean of squares, stopped as soon as `stop` says of the depth so far.
    fn read_as_depth_of(
        deep: impl Iterator<Item = f32>,
        count: usize,
        stop: Option<impl Fn(f32) -> bool>,
        reads: &mut u32,
        stops: &mut u32,
    ) -> Option<f32> {
        if count == 0 {
            return Some(0.0);
        }
        if stop.as_ref().is_some_and(|stop| stop(0.0)) {
            *stops += 1;
            return None;
        }
        let count = count as f32;
        let (mut worst, mut sum) = (0.0_f32, 0.0);
        for deep in deep {
            *reads += 1;
            worst = worst.max(deep);
            sum += deep * deep;
            if deep > 0.0
                && let Some(stop) = &stop
                && stop(worst + (sum / count).sqrt())
            {
                *stops += 1;
                return None;
            }
        }
        Some(worst + (sum / count).sqrt())
    }

    /// A field of depths for the property test: a garment's side as a plane, smooth, in steps (so that turns
    /// tie on their depths), with a region that reads infinitely or hugely deep, or not a number, or clear.
    #[derive(Clone, Copy, Debug)]
    struct Field {
        normal: Vec3,
        offset: f32,
        kind: u32,
    }

    impl Field {
        fn depth(self, point: Vec3) -> f32 {
            let deep = (self.offset - point.dot(self.normal)).max(0.0);
            match self.kind {
                0 => deep,
                1 => (deep * 100.0).floor() / 100.0,
                2 if deep > 0.05 => f32::INFINITY,
                3 if deep > 0.05 => 1e30,
                4 if deep > 0.08 => f32::NAN,
                5 => 0.0,
                _ => deep,
            }
        }
    }

    /// The bounded search turns a strand as the full one does, bit for bit, whatever the depths: ties on
    /// their depths and on their costs (the hold at the release after a reset, the heading that is the
    /// preferred direction, steps of depth), later turns of the same cost, measures stopped part way, and
    /// depths infinite, huge or not a number (M6 J1d).
    #[test]
    fn the_bounded_choice_is_the_full_one_whatever_the_depths() {
        let mut draws = Draws(0x2545_f491);
        let (mut full_reads, mut bounded_reads, mut stops, mut resets) = (0, 0, 0, 0);
        for case in 0..4000 {
            let along = (Vec3::NEG_Y + draws.vector() * 0.3).normalize();
            let previous = if draws.unit() < 0.3 {
                resets += 1;
                Relief::default()
            } else {
                let direction = draws.vector();
                Relief { direction, rotation: Relief::rotation(along, direction, draws.between(0.0, 30.0)) }
            };
            let since = match draws.next() % 4 {
                0 => Since::Cut,
                1 => Since::Ticks(if draws.unit() < 0.1 { 0.0 } else { draws.between(0.0, 2.5) }),
                2 => Since::Window(if draws.unit() < 0.3 { 0.0 } else { draws.between(0.0, 2.0) }),
                _ => Since::Ticks(1.0),
            };
            let side = if draws.unit() < 0.5 { -1.0 } else { 1.0 };
            let front = if draws.unit() < 0.5 { -1.0 } else { 1.0 };
            let route = (draws.unit() < 0.4).then(|| draws.vector());
            let probes: Vec<Vec3> = (1..=1 + draws.next() % 8)
                .map(|at| along * 0.05 * at as f32 + draws.vector() * 0.02)
                .collect();
            let field = |draws: &mut Draws| Field {
                normal: draws.vector().normalize_or(Vec3::Z),
                offset: draws.between(-0.1, 0.2),
                kind: draws.next() % 7,
            };
            let (now, ahead) = (field(&mut draws), field(&mut draws));
            let choose_as = |bounded: bool, reads: &mut u32, stops: &mut u32| {
                choose(previous, since, along, side, front, route, bounded, |rotation, loses| {
                    let deep = |field: Field| probes.iter().map(move |&probe| field.depth(rotation * probe));
                    let present = read_as_depth_of(
                        deep(now),
                        probes.len(),
                        loses.map(|loses| move |present| loses(present, 0.0)),
                        reads,
                        stops,
                    )?;
                    let ahead = read_as_depth_of(
                        deep(ahead),
                        probes.len(),
                        loses.map(|loses| move |ahead| loses(present, ahead)),
                        reads,
                        stops,
                    )?;
                    Some((present, ahead))
                })
            };
            let full = choose_as(false, &mut full_reads, &mut 0);
            let bounded = choose_as(true, &mut bounded_reads, &mut stops);
            let relief =
                |relief: Relief| (bits(relief.rotation), relief.direction.to_array().map(f32::to_bits));
            assert_eq!(
                relief(full),
                relief(bounded),
                "case {case}: {previous:?} {since:?} {route:?} {now:?} {ahead:?}: {full:?} against {bounded:?}"
            );
        }
        assert!(stops > 1000 && resets > 1000, "{stops} measures stopped, {resets} resets");
        assert!(bounded_reads < full_reads, "{bounded_reads} probes read bounded against {full_reads}");
    }

    /// An arm the solve's turns can bring within reach of a probe stays in its mask, one they can't is left
    /// out, and a read masked so gives every turn within the limit the depth an unmasked one does, bit for
    /// bit (M6 J1d).
    #[test]
    fn the_arms_left_out_of_a_probes_mask_are_out_of_its_reach() {
        let rotating = Vec3::new(0.02, -0.3, 0.01);
        let probe = Probe { fixed: Vec3::new(0.0, 0.1, 0.0), rotating, radius: 0.01 };
        let previous = Quat::from_axis_angle(Vec3::Z, 0.2);
        let point = probe.fixed + previous * rotating;
        for since in [Since::Cut, Since::Ticks(0.25), Since::Ticks(1.0), Since::Window(0.5)] {
            let turn = (turn_limit(since) * (1.0 + REACH_TURN_SLACK) + REACH_TURN_DEGREES).to_radians();
            let edge = 0.04 + probe.radius + LIMB_GAP + turn_limit(since).to_radians() * rotating.length();
            let away = Vec3::new(0.6, 0.0, 0.8);
            let arm = |beyond: f32| Placed {
                start: point + away * (edge + beyond),
                axis: Vec3::ZERO,
                radius: 0.04,
            };
            let limbs = [arm(-0.001), arm(0.0005), arm(0.002), arm(0.05)];
            let mut masks = Vec::new();
            let mut measures = ClearanceMeasures::default();
            reach_masks(&mut masks, &[probe], &limbs, previous, turn, &mut measures);
            assert_eq!(masks, [0b0011], "{since:?}");
            assert_eq!(measures.limb_tests, 4, "{since:?}");
        }

        // Probes about a small box of garment, arms about them, and turns within the limit.
        let vertices = [
            [-1.0, -1.0, -1.0],
            [1.0, -1.0, -1.0],
            [-1.0, 1.0, -1.0],
            [1.0, 1.0, -1.0],
            [-1.0, -1.0, 1.0],
            [1.0, -1.0, 1.0],
            [-1.0, 1.0, 1.0],
            [1.0, 1.0, 1.0],
        ]
        .map(|p| Vec3::from_array(p) * 0.06);
        let triangles = [
            [0, 2, 1],
            [1, 2, 3],
            [4, 5, 6],
            [5, 7, 6],
            [0, 4, 2],
            [2, 4, 6],
            [1, 3, 5],
            [3, 7, 5],
            [0, 1, 4],
            [1, 5, 4],
            [2, 6, 3],
            [3, 6, 7],
        ];
        let mut garment = Garment::new(&vertices, &triangles);
        garment.refit(&vertices);
        let mut draws = Draws(0x1b87_3593);
        let (mut culled, mut kept) = (0, 0);
        for _ in 0..200 {
            let along = (Vec3::NEG_Y + draws.vector() * 0.3).normalize();
            let probes: Vec<Probe> = (1..=6)
                .map(|at| Probe {
                    fixed: Vec3::new(0.0, 0.12, 0.0),
                    rotating: along * 0.04 * at as f32 + draws.vector() * 0.01,
                    radius: draws.between(0.0, 0.015),
                })
                .collect();
            let previous =
                Quat::from_axis_angle(draws.vector().normalize_or(Vec3::X), draws.between(0.0, 0.4));
            let limbs: Vec<Placed> = (0..6)
                .map(|_| Placed {
                    start: draws.vector() * 0.3,
                    axis: if draws.unit() < 0.3 { Vec3::ZERO } else { draws.vector() * 0.2 },
                    radius: draws.between(0.01, 0.05),
                })
                .collect();
            let since = [Since::Cut, Since::Ticks(draws.between(0.0, 2.5)), Since::Window(1.0)]
                [draws.next() as usize % 3];
            let limit = turn_limit(since);
            let turn = (limit * (1.0 + REACH_TURN_SLACK) + REACH_TURN_DEGREES).to_radians();
            let mut masks = Vec::new();
            reach_masks(&mut masks, &probes, &limbs, previous, turn, &mut ClearanceMeasures::default());
            let all = (1 << limbs.len()) - 1;
            culled += masks.iter().filter(|&&mask| mask != all).count();
            kept += masks.iter().filter(|&&mask| mask != 0).count();
            for _ in 0..20 {
                let target =
                    Quat::from_axis_angle(draws.vector().normalize_or(Vec3::Y), draws.between(0.0, 1.2))
                        * previous;
                let rotation = limited_turn(previous, target, limit);
                let read = |masks: Option<&[u32]>, garment: &mut Garment| {
                    depth_of(
                        rotation,
                        garment,
                        &LimbBins::new(&limbs, masks.is_some()),
                        NOBODY,
                        (&probes, masks),
                        &mut ClearanceMeasures::default(),
                        None::<fn(f32) -> bool>,
                    )
                };
                let whole = read(None, &mut garment).expect("a whole read");
                let masked = read(Some(&masks), &mut garment).expect("a whole read");
                assert_eq!(whole.to_bits(), masked.to_bits(), "{since:?}: {rotation:?}");
            }
        }
        assert!(culled > 100 && kept > 100, "{culled} probes with arms culled, {kept} with arms kept");
    }

    #[test]
    fn a_tied_turn_keeps_the_release_without_a_second_forecast() {
        let mut forecasts = 0;
        // 0.001 keeps the search open but costs less than the first four-degree turn.
        let relief = choose(Relief::default(), Since::Cut, Vec3::NEG_Y, 1.0, 1.0, None, true, |_, loses| {
            if loses.is_some_and(|loses| loses(0.001, 0.0)) {
                return None;
            }
            forecasts += 1;
            Some((0.001, 0.0))
        });
        assert_eq!(relief, Relief::default());
        assert_eq!(forecasts, 1);
    }

    #[test]
    fn relief_uses_presented_time_and_releases_without_a_branch_pop() {
        let tip = Vec3::NEG_Y * 0.35;
        let forward = |q: Quat| ((0.060 - (q * tip).z).max(0.0), 0.0);
        let backward = |q: Quat| ((0.060 + (q * tip).z).max(0.0), 0.0);
        let mut relief =
            choose(Relief::default(), Since::Cut, Vec3::NEG_Y, 1.0, 1.0, None, true, whole(forward));
        assert!(forward(relief.rotation).0 < 0.004);
        assert_eq!(
            choose(relief, Since::Ticks(0.0), Vec3::NEG_Y, 1.0, 1.0, None, true, whole(backward)),
            relief
        );
        for tick in 0..25 {
            let old = relief.rotation;
            relief = choose(relief, Since::Ticks(0.25), Vec3::NEG_Y, 1.0, 1.0, None, true, whole(backward));
            assert!(degrees_between(old, relief.rotation) < 1.14, "tick {tick}");
        }
        assert!(backward(relief.rotation).0 < 0.004);
        for _ in 0..48 {
            let before = degrees_between(relief.rotation, Quat::IDENTITY);
            relief =
                choose(relief, Since::Ticks(1.0), Vec3::NEG_Y, 1.0, 1.0, None, true, whole(|_| (0.0, 0.0)));
            assert!(degrees_between(relief.rotation, Quat::IDENTITY) <= before);
        }
        assert_eq!(relief.rotation, Quat::IDENTITY);
    }

    #[test]
    fn a_clear_releasing_strand_turns_toward_the_outer_sleeve_route() {
        let along = Vec3::NEG_Y;
        let previous =
            Relief { direction: Vec3::NEG_Z, rotation: Relief::rotation(along, Vec3::NEG_Z, 18.0) };
        let route = Vec3::new(-1.0, 0.0, -0.5);
        let next =
            choose(previous, Since::Ticks(1.0), along, -1.0, -1.0, Some(route), true, whole(|_| (0.0, 0.0)));
        assert!((next.rotation * along).x < -0.02);
        assert!(degrees_between(previous.rotation, next.rotation) <= 4.501);
        assert!(degrees_between(Quat::IDENTITY, next.rotation) < 18.0);
    }

    /// A solve's parts spread over the interval: those that read what others solve in order, so a strand
    /// never solves before the envelope it reads in the same interval, and the face's locks wherever is
    /// lightest, no tick taking more than an even share and a part. J1's weights spread as they did; the
    /// measured ones take the strands apart from their neighbours (M6 J1b).
    #[test]
    fn a_solves_parts_spread_over_the_interval_in_order_as_evenly_as_order_allows() {
        let heroine = |costs: &Costs, interval: u32| -> Vec<u32> {
            let ahead = if interval < 4 { costs.ahead_axis } else { 0 };
            [costs.pose]
                .into_iter()
                .chain([costs.axis; 3])
                .chain([ahead; 3])
                .chain([costs.strand; 12])
                .chain([costs.residual])
                .chain([costs.lock; LOCKS])
                .collect()
        };
        let parts = Clearance::parts(12);
        let ordered = parts - LOCKS;
        let order = |schedule| -> Vec<usize> {
            (POSE..STRANDS)
                .chain(strand_order(12, schedule).map(Clearance::strand_part))
                .chain(ordered - 1..parts)
                .collect()
        };
        let loads = |spread: &Spread, costs: &[u32]| {
            let mut loads = vec![0; spread.interval as usize];
            for (&tick, &cost) in spread.ticks.iter().zip(costs) {
                loads[tick as usize] += cost;
            }
            loads
        };
        let mut spread = Spread::new(parts);
        let j1 = order(ClearanceSchedule::J1);
        assert_eq!(j1, (0..parts).collect::<Vec<_>>());
        let costs = heroine(&Costs::H5, 3);
        spread.fit(3, &j1[..ordered], &j1[ordered..], |part| costs[part]);
        // The garment posed and its envelope; the forecast envelope, the strands and a face lock; the
        // residual and the other two.
        assert_eq!(loads(&spread, &costs), [545, 518, 565]);
        assert_eq!(spread.ticks[ordered..], [2, 1, 2]);
        let even = order(ClearanceSchedule::Even);
        assert_eq!(
            even[STRANDS..STRANDS + 12].iter().map(|&part| part - STRANDS).collect::<Vec<_>>(),
            [0, 8, 4, 2, 10, 6, 1, 9, 5, 3, 11, 7]
        );
        for (weights, order) in [(Costs::H5, &j1), (Costs::MEASURED, &even)] {
            for interval in 1..=8 {
                let costs = heroine(&weights, interval);
                spread.fit(interval, &order[..ordered], &order[ordered..], |part| costs[part]);
                let packed: Vec<_> = order[..ordered].iter().map(|&part| spread.ticks[part]).collect();
                assert!(packed.is_sorted(), "{interval}: {:?}", spread.ticks);
                let loads = loads(&spread, &costs);
                let share = costs.iter().sum::<u32>().div_ceil(interval);
                let most = *loads.iter().max().unwrap();
                let part = *costs.iter().max().unwrap();
                assert!(most < share.max(part) + part, "{interval}: {loads:?}");
            }
        }
        let costs = heroine(&Costs::MEASURED, 1);
        spread.fit(1, &even[..ordered], &even[ordered..], |part| costs[part]);
        assert!(spread.ticks.iter().all(|&tick| tick == 0));
        // Desktop-Low's interval by what the parts cost: no tick over 380 of the 1,381 a solve costs,
        // where J1's spread put every strand on one tick and every lock on another.
        let costs = heroine(&Costs::MEASURED, 4);
        spread.fit(4, &even[..ordered], &even[ordered..], |part| costs[part]);
        assert_eq!(loads(&spread, &costs), [307, 374, 380, 320]);
        spread.fit(4, &j1[..ordered], &j1[ordered..], |part| heroine(&Costs::H5, 4)[part]);
        assert_eq!(loads(&spread, &costs), [197, 508, 196, 480]);
        // A swap back's entry, as `Clearance::begin` spreads it with the heroine's parts at each interval a
        // Low or High tier runs her at: the chain at a cut's costs over the fewest ticks keeping each to the
        // interval's heaviest tick and one cut strand, then the residual and the locks.
        let mut entries = Vec::new();
        for interval in [2, 4, 8] {
            let steady = heroine(&Costs::MEASURED, interval);
            spread.fit(interval, &even[..ordered], &even[ordered..], |part| steady[part]);
            let most = spread.heaviest() + Costs::ACROSS_A_CUT.strand;
            let costs = heroine(&Costs::ACROSS_A_CUT, interval);
            let mut entry = Spread::new(parts);
            let (chain, rest) = (&even[..ordered - 1], &even[ordered - 1..]);
            let kept = entry.fit_within(interval, chain, rest, |part| costs[part], most);
            let ticks = entry.interval as usize - 1;
            let heaviest = entry.loads[..ticks].iter().copied().max().unwrap();
            assert!(kept && heaviest <= most, "{interval}: {:?} over {most}", entry.loads);
            entries.push((interval, ticks, heaviest, most));
        }
        // (The interval, the entry's ticks before the residual's and the locks', the heaviest, the bound.)
        assert_eq!(entries, [(2, 3, 980, 1063), (4, 7, 417, 576), (8, 8, 392, 393)]);
    }

    /// An entry's strands take its ticks deepest first, each tick in turn, and where they go `through`,
    /// every strand lying in at all solves on the entry's tick, past the bound, the clear ones keeping the
    /// spread's ticks in their order; a strand solved since the cut keeps its tick (M6 J1b, J1c).
    #[test]
    fn an_entrys_strands_solve_deepest_first() {
        let mut ticks = [0, 0, 1, 1, 2, 2, 3];
        let depths = [0.0, 0.5, 0.0, 0.2, 0.9, 0.0, 1.0];
        let due = deepest_first(&mut ticks, &depths, 0b011_1111, 0b000_0011, true);
        assert_eq!(ticks, [1, 0, 2, 0, 0, 2, 3], "the seventh solved since the cut");
        assert_eq!(due, 0b001_1010, "the three lying in, on the first tick");
        // Not through (a split chain's, whose window takes the rest): the deepest a tick each in turn.
        let mut ticks = [0, 0, 1, 1, 2, 2, 3];
        let due = deepest_first(&mut ticks, &depths, 0b011_1111, 0b000_0011, false);
        assert_eq!(ticks, [0, 1, 1, 2, 0, 2, 3], "0.9, 0.5 and 0.2 on ticks 0, 1 and 2");
        assert_eq!(due, 0b001_0001, "the deepest and the first clear one, on the first tick");
        // None due now (Desktop-Low's entry, whose tick solves no strand): in turn, through or not.
        for through in [true, false] {
            let mut ticks = [1, 1, 2, 2, 3, 3];
            let depths = [0.0, 0.0, 0.4, 0.0, 0.3, 0.5];
            assert_eq!(deepest_first(&mut ticks, &depths, 0b11_1111, 0, through), 0, "none due, none now");
            assert_eq!(ticks, [1, 2, 2, 3, 3, 1], "0.5, 0.4 and 0.3 on ticks 1, 2 and 3");
        }
        let mut ticks = [0, 0, 1, 1];
        assert_eq!(deepest_first(&mut ticks, &[0.0; 4], 0b1111, 0b0011, true), 0b0011);
        assert_eq!(ticks, [0, 0, 1, 1], "none through: the spread's own order");
        let mut slots = [1, 1, 1, 2, 3, 3];
        in_turn(&mut slots);
        assert_eq!(slots, [1, 2, 3, 1, 3, 1]);
    }

    /// A chest, and a strand hanging from it with a clearance turning it 24° off its pose and no
    /// garment, so a solve only releases it; and its springs, after their first frame at tick 8.
    fn turned_strand() -> (CharacterPose, SpringBones, SpringFrame, Clearance) {
        let joints = [
            Joint { name: "chest".into(), parent: None, rest: JointTransform::IDENTITY },
            Joint { name: "strand".into(), parent: Some(0), rest: JointTransform::IDENTITY },
            Joint {
                name: "end".into(),
                parent: Some(1),
                rest: JointTransform { translation: [0.0, -0.35, 0.0], ..JointTransform::IDENTITY },
            },
        ];
        let skeleton = Skeleton::new(&joints).to_cooked().unwrap();
        let mut pose = CharacterPose::new(Skeleton::read(&skeleton).unwrap(), &[], &[], Vec::new());
        let rig = CharacterRig {
            joint_count: 3,
            springs: vec![Spring {
                name: "strand".into(),
                joints: [1, 2]
                    .map(|joint| SpringJoint {
                        joint,
                        hit_radius: 0.0,
                        stiffness: 0.5,
                        gravity_power: 0.0,
                        gravity_dir: [0.0, -1.0, 0.0],
                        drag_force: 0.4,
                    })
                    .into(),
                tip: SpringTip::Joint,
                collider_groups: Vec::new(),
                center: None,
            }],
            ..CharacterRig::default()
        }
        .to_cooked()
        .unwrap();
        let mut springs = SpringBones::new(CharacterRig::read(&rig).unwrap(), &pose).unwrap();
        let frame = SpringFrame {
            world_from_model: Affine3A::IDENTITY,
            ticks: 8.0,
            active: true,
            pose_moved: false,
            wind: Vec3::ZERO,
        };
        springs.update(&mut pose, &frame);
        let clearance = Clearance {
            chest: 0,
            shirt: Vec::new(),
            shirt_morphs: Vec::new(),
            triangles: Vec::new(),
            limbs: Vec::new(),
            strands: vec![Strand {
                joints: vec![1, 2],
                tip: None,
                samples: Vec::new(),
                side: 1.0,
                front: 1.0,
                shoulder_route: None,
                relief: Relief { direction: Vec3::Z, rotation: Quat::from_rotation_x(24.0_f32.to_radians()) },
                before_window: None,
                lay: Lay::default(),
                previous_probes: Vec::with_capacity(6),
            }],
            garment: Garment::new(&[], &[]),
            ahead_garment: Garment::new(&[], &[]),
            posed_shirt: Vec::new(),
            previous_shirt: Vec::new(),
            posed_limbs: Vec::new(),
            previous_limbs: Vec::new(),
            ahead_limbs: Vec::new(),
            probes: Vec::with_capacity(6),
            ahead_probes: Vec::with_capacity(6),
            has_history: false,
            waking: false,
            residual: None,
            short_face: None,
            underarm: None,
            forecast: 0.0,
            pending: vec![0.0; Clearance::parts(1)],
            held: vec![0.0; Clearance::parts(1)],
            last: None,
            paused: 0,
            phase: 0,
            spread: Spread::new(Clearance::parts(1)),
            fitted: None,
            schedule: ClearanceSchedule::Even,
            entry_spread: Spread::new(Clearance::parts(1)),
            entering: false,
            ranking: false,
            shirt_first: false,
            search: ClearanceSearch::Bounded,
            measures: ClearanceMeasures::default(),
            built: Vec::new(),
            masks: Vec::new(),
            ahead_masks: Vec::new(),
            around: Around::NOBODY,
            who: Vec::new(),
            ahead_who: Vec::new(),
            soon: 0,
        };
        (pose, springs, frame, clearance)
    }

    /// A character that came to rest past the far band, where its clearance holds, solves it once it's nearer,
    /// though nothing about it moves; one that solved all along rests on.
    #[test]
    fn a_resting_character_coming_nearer_solves_its_clearance() {
        for far in [true, false] {
            let (mut pose, springs, mut frame, clearance) = turned_strand();
            let mut springs = springs.with_clearance(Some(HeroineClearance(Box::new(clearance))));
            springs.set_clearance_interval(if far { None } else { Some(4) });
            let turned = |springs: &SpringBones| {
                springs.clearance.as_ref().expect("its own").strands[0].relief.rotation.to_axis_angle().1
            };
            let start = turned(&springs);
            while !springs.is_resting() {
                frame.ticks += 1.0;
                springs.update(&mut pose, &frame);
            }
            let rested = turned(&springs);
            assert_eq!(rested == start, far, "it holds only past the far band");
            springs.set_clearance_interval(Some(2));
            frame.ticks += 1.0;
            assert_eq!(springs.is_due(frame.ticks, &frame.world_from_model, frame.wind), far);
            for _ in 0..12 {
                springs.update(&mut pose, &frame);
                frame.ticks += 1.0;
            }
            assert_eq!(turned(&springs) < rested, far, "from {rested} to {}", turned(&springs));
        }
    }

    /// A joint the clearance turns that no spring swings, here a chain's last whose tip is a joint, takes the
    /// turn once under a pose that holds still while the springs run, not again on every frame.
    #[test]
    fn a_held_pose_takes_an_unswung_joints_turn_once() {
        let (mut pose, springs, mut frame, mut clearance) = turned_strand();
        clearance.strands[0].joints = vec![2];
        let animated = pose.locals()[2].rotation;
        let relief = clearance.strands[0].relief.rotation;
        let mut springs = springs.with_clearance(Some(HeroineClearance(Box::new(clearance))));
        springs.set_clearance_interval(None);
        frame.pose_moved = true;
        for _ in 0..8 {
            frame.ticks += 1.0;
            springs.update(&mut pose, &frame);
            frame.pose_moved = false;
            let turned = degrees_between(pose.locals()[2].rotation, animated);
            let once = degrees_between(relief, Quat::IDENTITY);
            assert!((turned - once).abs() < 0.1, "at {}, turned {turned} degrees, not {once}", frame.ticks);
        }
    }

    /// [`turned_strand`]'s clearance with twelve strands, as the heroine has, each turned alike.
    fn twelve_strands() -> (CharacterPose, Clearance) {
        let (mut pose, _, _, mut clearance) = turned_strand();
        let strand = clearance.strands[0].clone();
        clearance.strands.resize(12, strand);
        let parts = Clearance::parts(12);
        clearance.pending = vec![0.0; parts];
        clearance.held = vec![0.0; parts];
        clearance.spread = Spread::new(parts);
        clearance.entry_spread = Spread::new(parts);
        let rest = turned_strand().0.locals()[1].rotation;
        pose.locals_mut()[1].rotation = rest;
        pose.finish();
        (pose, clearance)
    }

    /// A swap back on the Low tiers (M6 J1b): an entry after a cut spreads its strands at a cut's costs,
    /// so that, by the weights, no tick of the entry's interval carries more than the interval's own
    /// heaviest tick and one strand's first solve; the phones' chain solves every strand on the entry's
    /// tick. Each strand's first solve lands where a cut's whole solve would, and the interval's
    /// own spread takes over after. J1's schedule put the twelve on one tick.
    #[test]
    fn a_swap_back_spreads_a_cuts_strands_and_lands_each_as_a_whole_solve_would() {
        let parts = Clearance::parts(12);
        let strands = || (0..12).map(Clearance::strand_part);
        for (interval, entry, schedule) in [
            (4, SpringEntry::Seed, ClearanceSchedule::Even),
            (8, SpringEntry::Chain, ClearanceSchedule::Even),
            (8, SpringEntry::Chain, ClearanceSchedule::SplitChain),
            (4, SpringEntry::Seed, ClearanceSchedule::J1),
        ] {
            let what = format!("{entry:?} at {interval}, {schedule:?}");
            let (pose, mut clearance) = twelve_strands();
            let mut reference = twelve_strands().1;
            reference.reset();
            reference.solve_all(&mut pose.clone(), None);
            clearance.set_schedule(schedule);
            clearance.reset();
            // The tick of the entry each part first solved on, and what each tick's solves weigh.
            let mut first: Vec<Option<u32>> = vec![None; parts];
            let mut loads = Vec::new();
            for tick in 0..2 * interval {
                let mut pose = pose.clone();
                if tick == 0 {
                    clearance.enter(&mut pose, 100.0, Some(interval), 0.0, entry == SpringEntry::Chain);
                } else {
                    clearance.update(&mut pose, f64::from(100 + tick), 1.0, Some(interval), entry);
                }
                let mut load = 0;
                for part in (0..parts).filter(|&part| clearance.pending[part] == 0.0) {
                    let costs = if first[part].is_none() { &Costs::ACROSS_A_CUT } else { &Costs::MEASURED };
                    load += clearance.cost(part, interval, costs);
                    first[part].get_or_insert(tick);
                }
                loads.push(load);
            }
            let on: Vec<_> = strands().map(|part| first[part].expect("every strand solves")).collect();
            for (strand, whole) in clearance.strands.iter().zip(&reference.strands) {
                assert_eq!(strand.relief, whole.relief, "{what}: as across the cut");
            }
            match (schedule, entry) {
                (ClearanceSchedule::J1, _) => assert!(on.iter().all(|&tick| tick == on[0]), "{what}: {on:?}"),
                (ClearanceSchedule::SplitChain, _) => {
                    assert!(on.iter().all(|&tick| tick <= 1) && on.contains(&1), "{what}: {on:?}");
                }
                (_, SpringEntry::Chain) => assert!(on.iter().all(|&tick| tick == 0), "{what}: {on:?}"),
                _ => {
                    // This rig has no residual or face, so its interval's heaviest tick is lighter than the
                    // heroine's (380): the entry runs to its longest, and the garment and its axes alone weigh
                    // more than that and a strand.
                    let garment =
                        (POSE..AHEAD_AXES).map(|part| clearance.cost(part, 4, &Costs::ACROSS_A_CUT));
                    let most = (clearance.spread.heaviest() + Costs::ACROSS_A_CUT.strand).max(garment.sum());
                    assert!(loads.iter().all(|&load| load <= most), "{what}: {loads:?} over {most}");
                    for tick in 0..2 * interval {
                        assert!(on.iter().filter(|&&on| on == tick).count() <= 2, "{what}: {on:?}");
                    }
                    assert!(on.iter().max() < Some(&(2 * interval - 1)), "{what}: {on:?}");
                    assert!(on.iter().filter(|&&tick| tick == on[0]).count() < 12, "{what}: {on:?}");
                }
            }
            assert!(!clearance.entering, "{what}: the interval's own spread takes over");
            // At two ticks a frame, as the phones draw, no frame after the entry solves the whole: the entry's
            // spread ends at its own end, never late by its length.
            let mut paced = twelve_strands().1;
            paced.set_schedule(schedule);
            paced.reset();
            paced.enter(&mut pose.clone(), 100.0, Some(interval), 0.0, entry == SpringEntry::Chain);
            for frame in 1..=interval {
                let ticks = f64::from(100 + 2 * frame);
                let (_, whole) = paced.update(&mut pose.clone(), ticks, 2.0, Some(interval), entry);
                assert!(!whole, "{what}: frame {frame} solved the whole");
            }
        }
    }

    /// The entry's window (M6 J1b): after an entry's own tick, a strand not yet solved since the entry that
    /// lies in as it holds (here an arm swung through the twelve) solves on the next tick, off its own,
    /// turning out of it at a cut's reach; past the window the same arm moves no strand off its tick.
    #[test]
    fn an_entrys_window_solves_a_held_strand_lying_in_and_nothing_after() {
        let arm = Placed { start: Vec3::new(-0.2, -0.2, 0.0), axis: Vec3::new(0.4, 0.0, 0.0), radius: 0.05 };
        // Solved since the entry, or turned by the window, which keeps the cut (M6 J1c).
        let solved = |clearance: &Clearance| -> Vec<bool> {
            (0..12)
                .map(|strand| {
                    clearance.pending[Clearance::strand_part(strand)] < CUT
                        || clearance.strands[strand].before_window.is_some()
                })
                .collect()
        };
        let (pose, mut clearance) = twelve_strands();
        clearance.reset();
        clearance.enter(&mut pose.clone(), 100.0, Some(4), 0.0, false);
        assert!(solved(&clearance).contains(&false), "the entry's spread holds strands past its tick");
        let mut unarmed = twelve_strands().1;
        unarmed.reset();
        unarmed.enter(&mut pose.clone(), 100.0, Some(4), 0.0, false);
        unarmed.update(&mut pose.clone(), 101.0, 1.0, Some(4), SpringEntry::Seed);
        assert!(solved(&unarmed).contains(&false), "without the arm, strands wait for their ticks");
        clearance.posed_limbs = vec![arm];
        clearance.update(&mut pose.clone(), 101.0, 1.0, Some(4), SpringEntry::Seed);
        assert!(clearance.entering, "still in the entry's spread");
        assert!(
            solved(&clearance).iter().all(|&solved| solved),
            "each strand lying in solved on the tick after"
        );
        for strand in &clearance.strands {
            assert!(
                degrees_between(strand.relief.rotation, Quat::IDENTITY) > MAX_TURN_PER_TICK,
                "turned out"
            );
        }

        // Past the window, the same arm solves no strand off its tick.
        let steady = |armed: bool| {
            let (pose, mut clearance) = twelve_strands();
            clearance.reset();
            clearance.enter(&mut pose.clone(), 100.0, Some(4), 0.0, false);
            for tick in 1..12 {
                clearance.update(&mut pose.clone(), f64::from(100 + tick), 1.0, Some(4), SpringEntry::Seed);
            }
            assert!(!clearance.entering, "the window is over");
            if armed {
                clearance.posed_limbs = vec![arm];
            }
            clearance.update(&mut pose.clone(), 112.0, 1.0, Some(4), SpringEntry::Seed);
            clearance.pending.iter().map(|&pending| pending == 0.0).collect::<Vec<_>>()
        };
        let parts = steady(true);
        assert_eq!(parts, steady(false));
        assert!(parts[STRANDS..STRANDS + 12].contains(&false), "some strand holds this tick");
    }

    /// The entry's window on a fractional tick (a fix after M6 J1b's review): an entry drawn at 100.6 and a frame at
    /// 101.4 (a span of 0.8) reach the interval's next tick, and the window takes every strand lying in on
    /// that frame, not only on a whole tick past the entry.
    #[test]
    fn an_entrys_window_takes_a_fractional_first_tick() {
        let arm = Placed { start: Vec3::new(-0.2, -0.2, 0.0), axis: Vec3::new(0.4, 0.0, 0.0), radius: 0.05 };
        let (pose, mut clearance) = twelve_strands();
        clearance.reset();
        clearance.enter(&mut pose.clone(), 100.6, Some(4), 0.0, false);
        let held = (0..12).filter(|&strand| clearance.pending[Clearance::strand_part(strand)] >= CUT).count();
        assert!(held > 2, "the entry's spread holds strands past its tick");
        for strand in 0..12 {
            let pending = clearance.pending[Clearance::strand_part(strand)];
            assert!(
                pending == 0.0 || pending == CUT,
                "the entry's own frame holds exactly the cut: {pending}"
            );
        }
        clearance.posed_limbs = vec![arm];
        clearance.update(&mut pose.clone(), 101.4, 0.8, Some(4), SpringEntry::Seed);
        for strand in 0..12 {
            let turned = clearance.pending[Clearance::strand_part(strand)] < CUT
                || clearance.strands[strand].before_window.is_some();
            assert!(turned, "strand {strand} waited");
        }
    }

    /// A window solve whose one turn a direction meets an arm on the far side (a fix after M6 J1b's review): three
    /// arms across the twelve strands, one through them and one each side of where a turn of `wanted` puts
    /// them. The window's solves still end clear, by the halving between the release and the best turn,
    /// where the tick's own two cut searches leave theirs a hair in.
    #[test]
    fn a_window_solve_against_an_arm_where_its_turn_lands() {
        let (pose, mut clearance) = twelve_strands();
        let chest_from_model = pose.model()[clearance.chest].inverse();
        let strand = clearance.strands[0].clone();
        let along =
            strand_probes(&strand, pose.model(), chest_from_model, &mut clearance.probes).expect("a strand");
        let root = clearance.probes[0].fixed;
        let across = (Vec3::X - along * along.x).normalize();
        let aside = along.cross(across);
        let arm = |at: Vec3, radius| Placed { start: at - across * 0.2, axis: across * 0.4, radius };
        // The strand's probes lie a sixth of its 35 cm apart: one arm through the third, and one each side
        // where a turn of 28°, `wanted` for a strand this deep, puts the fifth.
        let (sin, cos) = 28.0_f32.to_radians().sin_cos();
        let fifth = 0.35 * 5.0 / 6.0;
        let arms = [
            arm(root + along * 0.175, 0.02),
            arm(root + along * fifth * cos + aside * fifth * sin, 0.03),
            arm(root + along * fifth * cos - aside * fifth * sin, 0.03),
        ];
        clearance.reset();
        clearance.enter(&mut pose.clone(), 100.0, Some(4), 0.0, false);
        let held: Vec<usize> =
            (0..12).filter(|&strand| clearance.pending[Clearance::strand_part(strand)] >= CUT).collect();
        let depth = |clearance: &mut Clearance, strand: usize| {
            let held = clearance.strands[strand].clone();
            strand_probes(&held, pose.model(), chest_from_model, &mut clearance.probes).expect("a strand");
            penetration(
                held.relief.rotation,
                &mut clearance.garment,
                &LimbBins::new(&clearance.posed_limbs, true),
                NOBODY,
                &clearance.probes,
                &mut ClearanceMeasures::default(),
            )
        };
        clearance.posed_limbs = arms.to_vec();
        assert!(depth(&mut clearance, held[0]) > CLEAR, "lying in as it holds");
        clearance.update(&mut pose.clone(), 101.0, 1.0, Some(4), SpringEntry::Seed);
        let windowed = |strand: &&usize| clearance.entry_spread.ticks[Clearance::strand_part(**strand)] > 1;
        let by_window: Vec<usize> = held.iter().filter(windowed).copied().collect();
        assert_eq!(by_window.len(), 10, "two on the tick's own, ten by the window");
        for strand in by_window {
            let turned = &clearance.strands[strand];
            assert!(
                turned.before_window.is_some() && turned.relief != Relief::default(),
                "strand {strand} turned"
            );
            let deep = depth(&mut clearance, strand);
            assert!(deep < CLEAR, "strand {strand} left {deep} deep by the window");
        }
    }

    #[test]
    fn lod_wake_retains_drawn_relief_at_a_frozen_clock() {
        let (mut pose, mut springs, mut frame, mut clearance) = turned_strand();
        clearance.solve_all(&mut pose, Some(0.0));
        springs.clearance = Some(Box::new(clearance));
        let drawn = pose.locals()[1].rotation;
        assert!(degrees_between(drawn, Quat::IDENTITY) > 23.9);

        springs.update(&mut pose, &SpringFrame { active: false, ..frame });
        springs.update(&mut pose, &frame);
        assert_eq!(pose.locals()[1].rotation, drawn);

        springs.update(&mut pose, &SpringFrame { active: false, ..frame });
        frame.ticks += 0.25;
        springs.update(&mut pose, &frame);
        let release = degrees_between(pose.locals()[1].rotation, drawn);
        assert!((0.5..=1.126).contains(&release), "released {release} degrees");

        springs.reset();
        springs.update(&mut pose, &frame);
        assert_eq!(pose.locals()[1].rotation, Quat::IDENTITY);
    }

    /// A light tier's clearance spreads its solve over the interval: the garment posed first, the strand
    /// last, each taking every tick since it last solved, and on each frame the parts that don't solve
    /// write what they last solved, unchanged. An interval runs out before the next begins, however
    /// many ticks a frame draws, and a frame a whole interval late solves every part. Held, it writes
    /// and solves nothing more however long it waits.
    #[test]
    fn a_clearance_at_an_interval_spreads_its_parts_over_it_and_holds_each_between() {
        let (mut pose, _, _, mut clearance) = turned_strand();
        let rest = pose.locals()[1].rotation;
        let mut update = |clearance: &mut Clearance, ticks: f64, span: f64, interval| {
            pose.locals_mut()[1].rotation = rest;
            pose.finish();
            clearance.update(&mut pose, ticks, span, interval, SpringEntry::Settle);
            degrees_between(pose.locals()[1].rotation, rest)
        };
        let strand = Clearance::strand_part(0);
        let pending = |clearance: &Clearance| (clearance.pending[POSE], clearance.pending[strand]);
        let full = degrees_between(clearance.strands[0].relief.rotation, Quat::IDENTITY);
        // The first update solves every part: over one tick, which releases some of the turn.
        let solved = update(&mut clearance, 8.0, 1.0, Some(2));
        assert!(solved < full - 1.0 && solved > 15.0, "{solved} of {full}");
        assert_eq!(pending(&clearance), (0.0, 0.0));
        // Then each interval of two ticks poses the garment on its first and solves the strand on its
        // second, over both ticks since it last did, releasing more than one tick did.
        assert_eq!(update(&mut clearance, 9.0, 1.0, Some(2)), solved);
        assert_eq!((clearance.spread.ticks[POSE], clearance.spread.ticks[strand]), (0, 1));
        assert_eq!(pending(&clearance), (0.0, 1.0));
        let twice = update(&mut clearance, 10.0, 1.0, Some(2));
        assert!(solved - twice > full - solved, "{twice} after {solved}");
        assert_eq!(pending(&clearance), (1.0, 0.0));
        let relief = clearance.strands[0].relief;
        assert_eq!(update(&mut clearance, 11.0, 1.0, Some(2)), twice);
        assert_eq!(clearance.strands[0].relief, relief);
        // An interval of four takes the garment's envelope a tick an axis, the strand with the last.
        update(&mut clearance, 12.0, 1.0, Some(4));
        assert_eq!(clearance.spread.ticks[..=strand], [0, 1, 2, 3, 3, 3, 3, 3]);
        assert_eq!(pending(&clearance), (0.0, 2.0));
        // Two ticks a frame: the axes on the first, then the last axis and the strand, the interval's
        // tick left over; the next frame begins the next interval. (The last axis last solved at 11, with
        // the others on the first tick of the interval of two.)
        update(&mut clearance, 14.0, 2.0, Some(4));
        assert_eq!(pending(&clearance), (2.0, 4.0));
        assert_eq!(clearance.pending[AXES + 2], 3.0);
        update(&mut clearance, 16.0, 2.0, Some(4));
        assert_eq!(pending(&clearance), (4.0, 0.0));
        update(&mut clearance, 18.0, 2.0, Some(4));
        assert_eq!(pending(&clearance), (0.0, 2.0));
        // A frame a whole interval late solves every part (that it has: no residual or face here).
        update(&mut clearance, 22.0, 4.0, Some(4));
        assert!(clearance.pending[..=strand].iter().all(|&pending| pending == 0.0));
        // Out of range, it holds.
        let relief = clearance.strands[0].relief;
        let held = update(&mut clearance, 14.0, 1.0, None);
        for ticks in 15..40 {
            assert_eq!(update(&mut clearance, f64::from(ticks), 1.0, None), held);
        }
        assert_eq!(clearance.strands[0].relief, relief);
        // An interval of 1 solves at every update, however short.
        let mut reference = turned_strand().3;
        reference.solve_all(&mut turned_strand().0, Some(1.0));
        let (mut pose, _, _, mut every) = turned_strand();
        every.update(&mut pose, 8.25, 1.0, Some(1), SpringEntry::Seed);
        assert_eq!(every.strands[0].relief, reference.strands[0].relief);
        every.update(&mut pose, 8.5, 0.25, Some(1), SpringEntry::Seed);
        assert_ne!(every.strands[0].relief, reference.strands[0].relief);
    }

    /// A seeded entry (M6 J1) solves only its interval's first tick, the garment posed, with the strand
    /// holding what it held: nothing turns on the entry's frame but what a tick's share of the solve
    /// does. The strand solves on its own tick (after a cut, its tick of the entry's spread, M6 J1b), and
    /// its first solve after a cut goes where a cut's whole solve would, and after a wake where one over
    /// the time slept would. An entry settled by solving solves every part on its frame, and again on the
    /// first update at the interval.
    #[test]
    fn a_seeded_entry_solves_its_intervals_first_tick_and_each_part_on_its_own() {
        let strand = Clearance::strand_part(0);
        let (fresh, ..) = turned_strand();
        let rest = fresh.locals()[1].rotation;
        let posed = || {
            let (mut pose, ..) = turned_strand();
            pose.locals_mut()[1].rotation = rest;
            pose.finish();
            pose
        };
        let mut pose = posed();
        // Each update reads the pose as the animation made it, as a frame does.
        let mut update = |clearance: &mut Clearance, ticks: f64| {
            pose.locals_mut()[1].rotation = rest;
            pose.finish();
            clearance.update(&mut pose, ticks, 1.0, Some(4), SpringEntry::Seed)
        };
        let relief = |clearance: &Clearance| clearance.strands[0].relief;
        // After a cut the entry's spread puts the strand on its second tick; after a wake, the interval's
        // own puts it on its last.
        for (wake, elapsed, on) in [(None, None, 1), (Some(6.0), Some(9.0), 3)] {
            let mut entering = turned_strand().3;
            if wake.is_some() {
                entering.sleep();
            }
            let held = relief(&entering);
            let mut reference = turned_strand().3;
            reference.solve_all(&mut posed(), elapsed);
            let (parts, whole) = entering.enter(&mut posed(), 8.0, Some(4), wake.unwrap_or(0.0), false);
            assert!(parts > 0 && parts < Clearance::parts(1) as u32 && !whole, "{parts} parts");
            assert_eq!((entering.spread.ticks[POSE], entering.spread.ticks[strand]), (0, 3));
            assert_eq!(relief(&entering), held, "the strand holds what it held");
            assert_eq!(entering.entering, wake.is_none(), "a cut's entry takes its own spread");
            for ticks in (1..on).map(|tick| 8.0 + f64::from(tick)) {
                assert!(!update(&mut entering, ticks).1);
                assert_eq!(relief(&entering), held);
            }
            update(&mut entering, 8.0 + f64::from(on));
            assert_ne!(relief(&entering), held, "{wake:?}");
            assert_eq!(
                relief(&entering),
                relief(&reference),
                "{wake:?}: as across the cut, or over the sleep"
            );
            assert_eq!(entering.pending[strand], 0.0);
        }
        // Solving the chain: a reset's entry turns the strand out on its frame, where a cut's whole solve
        // puts it, on either schedule; a wake's holds what it held, seeded.
        let mut reference = turned_strand().3;
        reference.solve_all(&mut posed(), None);
        for schedule in [ClearanceSchedule::Even, ClearanceSchedule::J1] {
            let mut chained = turned_strand().3;
            chained.set_schedule(schedule);
            let (parts, _) = chained.enter(&mut posed(), 8.0, Some(4), 0.0, true);
            assert!(parts >= chained.chain_parts().count_ones(), "{schedule:?}: {parts}");
            assert_eq!(
                relief(&chained),
                relief(&reference),
                "{schedule:?}: the chain lands as across the cut"
            );
        }
        let mut woken = turned_strand().3;
        woken.sleep();
        let held = relief(&woken);
        woken.enter(&mut posed(), 8.0, Some(4), 6.0, true);
        assert_eq!(relief(&woken), held, "a wake stays seeded");
        // A cut while asleep still lands as across it once the strand solves.
        let mut slept = turned_strand().3;
        slept.reset();
        slept.pending.fill(CUT);
        slept.sleep();
        assert!(slept.pending.iter().all(|&pending| pending == CUT));
        let mut settled = turned_strand().3;
        assert_eq!(settled.settle(&mut posed(), 0.0), (Clearance::parts(1) as u32, true));
        let mut pose = posed();
        assert!(settled.update(&mut pose, 9.0, 1.0, Some(4), SpringEntry::Settle).1, "and whole again");
    }

    /// A character that leaves the lead and comes back (M6 J1) begins an interval on its return, solving
    /// that tick's parts, the strand holding what it drew as it waited and solving on its own tick; an
    /// entry settled by solving comes back whole. A rig's entry seeded at an interval solves a tick's
    /// share; settled, the whole.
    #[test]
    fn a_return_to_the_lead_spreads_its_solve() {
        for entry in [SpringEntry::Seed, SpringEntry::Chain, SpringEntry::Settle] {
            let (mut pose, mut springs, mut frame, clearance) = turned_strand();
            let rest = pose.locals()[1].rotation;
            springs.clearance = Some(Box::new(clearance));
            springs.set_entry(entry);
            springs.set_clearance_interval(Some(4));
            frame.pose_moved = true;
            let mut next = |springs: &mut SpringBones, pace: SpringPace| {
                springs.set_pace(pace);
                frame.ticks += 1.0;
                pose.locals_mut()[1].rotation = rest;
                pose.finish();
                springs.update(&mut pose, &frame)
            };
            let relief =
                |springs: &SpringBones| springs.clearance.as_ref().expect("fitted").strands[0].relief;
            for _ in 0..8 {
                next(&mut springs, SpringPace::Lead);
            }
            let work = next(&mut springs, SpringPace::Step);
            assert_eq!(work.clearance_parts, 0, "{entry:?}: a character taking turns holds");
            let drawn = relief(&springs);
            let back = next(&mut springs, SpringPace::Lead);
            match entry {
                SpringEntry::Seed | SpringEntry::Chain => {
                    assert!(back.clearance_parts > 0 && !back.clearance_whole, "{back:?}");
                    assert_eq!(relief(&springs), drawn, "the strand holds what it drew");
                    for _ in 0..2 {
                        next(&mut springs, SpringPace::Lead);
                        assert_eq!(relief(&springs), drawn);
                    }
                    next(&mut springs, SpringPace::Lead);
                    assert_ne!(relief(&springs), drawn, "and solves on its own tick");
                }
                SpringEntry::Settle => assert!(back.clearance_whole, "{back:?}"),
            }
            springs.reset();
            let entered = next(&mut springs, SpringPace::Lead);
            assert!(entered.entered, "{entry:?}");
            if entry == SpringEntry::Seed {
                assert!(!entered.clearance_whole, "{entered:?}");
            }
            if entry == SpringEntry::Settle {
                assert!(entered.clearance_whole, "{entered:?}");
            }
        }
    }

    /// A lead back from past the far band, where nothing solves, begins an interval: its parts solve on their
    /// own ticks of it, not all on the frame of the return. One straddling that band's edge, there and back
    /// every tick, goes on through its interval, so it still solves every strand in its turn.
    #[test]
    fn a_return_from_the_far_band_spreads_its_solve() {
        let (pose, mut clearance) = twelve_strands();
        let mut ticks = 0.0;
        let mut next = |clearance: &mut Clearance, interval| {
            ticks += 1.0;
            clearance.update(&mut pose.clone(), ticks, 1.0, interval, SpringEntry::Seed)
        };
        for _ in 0..8 {
            next(&mut clearance, Some(4));
        }
        for _ in 0..8 {
            assert_eq!(next(&mut clearance, None), (0, false), "it holds past the far band");
        }
        let mut solved = 0;
        for tick in 0..4 {
            let (parts, whole) = next(&mut clearance, Some(4));
            assert!(!whole, "every one of {parts} parts on tick {tick} of the return");
            solved += parts;
        }
        assert_eq!(solved, clearance.every_part().count_ones(), "each part once in the interval");
        for tick in 0..16 {
            next(&mut clearance, (tick % 2 == 1).then_some(4));
            for strand in 0..12 {
                let waited = clearance.pending[Clearance::strand_part(strand)];
                assert!(waited < 8.0, "strand {strand} waited {waited} ticks at the band's edge");
            }
        }
    }

    /// The return spreads its solve however many ticks a frame draws, after a hold of any length: back from one
    /// frame past the far band at two ticks a frame, four have passed, a whole interval, and two of them were held.
    #[test]
    fn a_return_from_the_far_band_spreads_its_solve_at_any_frame_rate() {
        for span in [0.5, 1.0, 2.0, 3.0] {
            for held in 1..8 {
                let (pose, mut clearance) = twelve_strands();
                let mut ticks = 0.0;
                let mut next = |clearance: &mut Clearance, interval| {
                    ticks += span;
                    clearance.update(&mut pose.clone(), ticks, span, interval, SpringEntry::Seed)
                };
                let what = format!("{span} ticks a frame, {held} frames held");
                for _ in 0..8 {
                    next(&mut clearance, Some(4));
                }
                // Held a whole interval, each return begins one, and what those never reach starves in the end.
                for round in 0..if f64::from(held) * span < 4.0 { 12 } else { 1 } {
                    for _ in 0..held {
                        assert_eq!(next(&mut clearance, None), (0, false), "{what}: it holds");
                    }
                    for frame in 0..2 {
                        let (parts, whole) = next(&mut clearance, Some(4));
                        assert!(!whole, "{what}: every one of {parts} parts, return {round}, frame {frame}");
                    }
                }
            }
        }
    }

    /// A character in and out of the lead every tick, or in and out of sight, begins an interval at each return:
    /// a strand on its last tick still solves within two whole intervals drawn at one.
    #[test]
    fn a_lead_that_comes_and_goes_starves_no_part() {
        for (away, pace, active) in
            [("taking turns", SpringPace::Step, true), ("out of sight", SpringPace::Lead, false)]
        {
            let (mut pose, mut springs, mut frame, clearance) = turned_strand();
            let rest = pose.locals()[1].rotation;
            springs.clearance = Some(Box::new(clearance));
            springs.set_entry(SpringEntry::Seed);
            springs.set_clearance_interval(Some(4));
            frame.pose_moved = true;
            let mut next = |springs: &mut SpringBones, pace: SpringPace, active: bool| {
                springs.set_pace(pace);
                frame.ticks += 1.0;
                frame.active = active;
                pose.locals_mut()[1].rotation = rest;
                pose.finish();
                springs.update(&mut pose, &frame);
                springs.clearance.as_ref().expect("fitted").strands[0].relief
            };
            for _ in 0..8 {
                next(&mut springs, SpringPace::Lead, true);
            }
            let mut drawn = next(&mut springs, pace, active);
            let mut solved = Vec::new();
            for turn in 1..=24 {
                let relief = next(&mut springs, SpringPace::Lead, true);
                if relief != drawn {
                    solved.push(turn);
                }
                drawn = relief;
                assert_eq!(next(&mut springs, pace, active), drawn, "{away}, it holds");
            }
            assert!(solved.first().is_some_and(|&first| first <= 8), "{away}: {solved:?}");
            assert!(solved.windows(2).all(|pair| pair[1] - pair[0] <= 8), "{away}: {solved:?}");
        }
    }

    /// An interval begun again every frame (a lead straddling a band's edge, 2 and 4 by turns) still
    /// solves a strand on a later tick of the spread within two of the longer intervals (M6 J1).
    #[test]
    fn an_interval_begun_again_every_frame_starves_no_part() {
        let (fresh, ..) = turned_strand();
        let rest = fresh.locals()[1].rotation;
        let (mut pose, _, _, mut clearance) = turned_strand();
        let strand = Clearance::strand_part(0);
        let mut solved = Vec::new();
        for tick in 1..=24 {
            pose.locals_mut()[1].rotation = rest;
            pose.finish();
            let interval = if tick % 2 == 0 { 2 } else { 4 };
            clearance.update(&mut pose, f64::from(tick), 1.0, Some(interval), SpringEntry::Seed);
            if clearance.held[strand] == 0.0 {
                solved.push(tick);
            }
        }
        assert!(!solved.is_empty() && solved.windows(2).all(|pair| pair[1] - pair[0] <= 8), "{solved:?}");
        assert!(solved[0] <= 8, "{solved:?}");
    }

    /// A swap back with the lead straddling Desktop-Low's band edge, 4 and 8 by turns every tick (M6 J1b):
    /// the entry's spread runs on to its end across the changes, so its strands still solve two a tick at
    /// most, each once, rather than starving and then landing together as the swap back's spike.
    #[test]
    fn an_entry_across_interval_changes_keeps_its_spread() {
        let parts = Clearance::parts(12);
        let (pose, mut clearance) = twelve_strands();
        clearance.reset();
        let mut first: Vec<Option<u32>> = vec![None; parts];
        for tick in 0..16 {
            let interval = if tick % 2 == 0 { 4 } else { 8 };
            let mut pose = pose.clone();
            if tick == 0 {
                clearance.enter(&mut pose, 100.0, Some(interval), 0.0, false);
            } else {
                clearance.update(&mut pose, f64::from(100 + tick), 1.0, Some(interval), SpringEntry::Seed);
            }
            for part in (0..parts).filter(|&part| clearance.pending[part] == 0.0) {
                first[part].get_or_insert(tick);
            }
        }
        let on: Vec<_> = (0..12).map(|strand| first[Clearance::strand_part(strand)]).collect();
        assert!(on.iter().all(Option::is_some), "{on:?}");
        for tick in 0..16 {
            assert!(on.iter().filter(|&&on| on == Some(tick)).count() <= 2, "{on:?}");
        }

        // An entry begun at 4 kept as the interval shortens to 2 (Desktop-High's band, the camera closing
        // inside 12 m, a fix after M6 J1b's review): it starves by its own length, so the strands on its later ticks
        // still come on them, never all at once on the fourth.
        let (pose, mut clearance) = twelve_strands();
        clearance.reset();
        let mut first: Vec<Option<u32>> = vec![None; parts];
        for tick in 0..16 {
            let mut pose = pose.clone();
            if tick == 0 {
                clearance.enter(&mut pose, 100.0, Some(4), 0.0, false);
            } else {
                clearance.update(&mut pose, f64::from(100 + tick), 1.0, Some(2), SpringEntry::Seed);
            }
            for part in (0..parts).filter(|&part| clearance.pending[part] == 0.0) {
                first[part].get_or_insert(tick);
            }
        }
        let on: Vec<_> = (0..12).map(|strand| first[Clearance::strand_part(strand)]).collect();
        assert!(on.iter().all(Option::is_some), "{on:?}");
        for tick in 0..16 {
            assert!(on.iter().filter(|&&on| on == Some(tick)).count() <= 2, "4 then 2: {on:?}");
        }
    }

    /// Twelve strands hanging 35 cm from a chest, 5 cm apart along x, and a shirt: a slab 8 cm thick
    /// across the six on the left, 12 to 30 cm below their roots, out of which a turn of about 16° or more
    /// takes a strand. The shirt is skinned to the chest, so posing the garment puts it there.
    fn slab_strands() -> (CharacterPose, Clearance) {
        let mut joints = vec![Joint { name: "chest".into(), parent: None, rest: JointTransform::IDENTITY }];
        for strand in 0..12 {
            let x = -0.275 + 0.05 * strand as f32;
            joints.push(Joint {
                name: format!("strand{strand}"),
                parent: Some(0),
                rest: JointTransform { translation: [x, 0.0, 0.0], ..JointTransform::IDENTITY },
            });
            joints.push(Joint {
                name: format!("end{strand}"),
                parent: Some(u16::try_from(joints.len() - 1).unwrap()),
                rest: JointTransform { translation: [0.0, -0.35, 0.0], ..JointTransform::IDENTITY },
            });
        }
        // An arm across the strands on the right, and its forearm out past them ([`armed_slab`]).
        joints.push(Joint {
            name: "arm".into(),
            parent: Some(0),
            rest: JointTransform { translation: [0.15, -0.22, 0.0], ..JointTransform::IDENTITY },
        });
        joints.push(Joint {
            name: "forearm".into(),
            parent: Some(SLAB_ARM as u16),
            rest: JointTransform { translation: [0.35, 0.0, 0.0], ..JointTransform::IDENTITY },
        });
        let skeleton = Skeleton::new(&joints).to_cooked().unwrap();
        let pose = CharacterPose::new(Skeleton::read(&skeleton).unwrap(), &[], &[], Vec::new());
        let (lo, hi) = (Vec3::new(-0.30, -0.30, -0.04), Vec3::new(0.0, -0.12, 0.04));
        let rest: Vec<Vec3> = (0..8)
            .map(|corner| {
                Vec3::new(
                    if corner & 1 == 0 { lo.x } else { hi.x },
                    if corner & 2 == 0 { lo.y } else { hi.y },
                    if corner & 4 == 0 { lo.z } else { hi.z },
                )
            })
            .collect();
        let triangles = vec![
            [0, 2, 1],
            [1, 2, 3],
            [4, 5, 6],
            [5, 7, 6],
            [0, 4, 2],
            [2, 4, 6],
            [1, 3, 5],
            [3, 7, 5],
            [0, 1, 4],
            [1, 5, 4],
            [2, 6, 3],
            [3, 6, 7],
        ];
        let on_chest = |local: Vec3| Point {
            parts: [
                Influence { joint: 0, local, weight: 1.0 },
                Influence::default(),
                Influence::default(),
                Influence::default(),
            ],
        };
        let (_, mut clearance) = twelve_strands();
        for (index, strand) in clearance.strands.iter_mut().enumerate() {
            strand.joints = vec![1 + 2 * index, 2 + 2 * index];
        }
        clearance.shirt = rest.iter().copied().map(on_chest).collect();
        clearance.garment = Garment::new(&rest, &triangles);
        clearance.ahead_garment = clearance.garment.clone();
        clearance.triangles = triangles;
        clearance.posed_shirt = vec![Vec3::ZERO; rest.len()];
        clearance.previous_shirt = vec![Vec3::ZERO; rest.len()];
        (pose, clearance)
    }

    /// [`slab_strands`]' arm joint, and its forearm's after it.
    const SLAB_ARM: usize = 25;

    /// [`slab_strands`] with an arm through the five strands on the right and a forearm out past every strand.
    fn armed_slab() -> (CharacterPose, Clearance) {
        let (pose, mut clearance) = slab_strands();
        clearance.limbs = vec![
            Limb { joint: SLAB_ARM, offset: Vec3::X * -0.12, tail: Vec3::X * 0.12, radius: 0.025 },
            Limb { joint: SLAB_ARM + 1, offset: Vec3::ZERO, tail: Vec3::X * 0.1, radius: 0.03 },
        ];
        let placed = vec![Placed::default(); clearance.limbs.len()];
        clearance.posed_limbs.clone_from(&placed);
        clearance.previous_limbs.clone_from(&placed);
        clearance.ahead_limbs = placed;
        (pose, clearance)
    }

    /// `pose` as an animation puts it on `frame`: each strand swung back and forth and to the side, and the
    /// arm too where there is one, each at its own rate.
    fn swung(pose: &CharacterPose, frame: u32) -> CharacterPose {
        let mut swung = pose.clone();
        let at = frame as f32;
        let joints = swung.locals().len();
        for (index, joint) in (1..joints.min(25)).step_by(2).enumerate() {
            let phase = at * 0.37 + index as f32;
            swung.locals_mut()[joint].rotation =
                Quat::from_rotation_x(0.5 * phase.sin()) * Quat::from_rotation_z(0.25 * (phase * 0.6).cos());
        }
        if joints > SLAB_ARM {
            swung.locals_mut()[SLAB_ARM].rotation = Quat::from_rotation_z(0.3 * (at * 0.23).sin());
        }
        swung.finish();
        swung
    }

    /// A cut or a sleep ends the motion the forecast reads: a strand first solved after it, on an update that
    /// poses the garment again and so forecasts, has nothing of its own to forecast from yet, and turns as one
    /// with no motion behind it does.
    #[test]
    fn a_gap_leaves_no_strand_motion_from_before_it() {
        for asleep in [false, true] {
            for (interval, from) in
                [2, 4].into_iter().flat_map(|interval| (0..12).map(move |from| (interval, from)))
            {
                let (pose, mut clearance) = armed_slab();
                clearance.solve_all(&mut swung(&pose, from), None);
                if asleep {
                    clearance.sleep();
                } else {
                    clearance.reset();
                }
                let mut without = clearance.clone();
                for strand in &mut without.strands {
                    strand.previous_probes.clear();
                }
                for frame in 0..2 * interval {
                    let animated = swung(&pose, from + 8 + frame);
                    // A frame a tick long, but for a slow one right after the gap.
                    let span = if frame == 1 { f64::from(interval) } else { 1.0 };
                    let ticks = 100.0 + if frame == 0 { 0.0 } else { f64::from(interval + frame - 1) };
                    for clearance in [&mut clearance, &mut without] {
                        let mut drawn = animated.clone();
                        if frame == 0 {
                            clearance.enter(&mut drawn, ticks, Some(interval), 3.0, false);
                        } else {
                            clearance.update(&mut drawn, ticks, span, Some(interval), SpringEntry::Seed);
                        }
                    }
                    for (strand, without) in clearance.strands.iter().zip(&without.strands) {
                        assert_eq!(
                            strand.relief, without.relief,
                            "asleep {asleep}, interval {interval}, from {from}, frame {frame}"
                        );
                    }
                }
            }
        }
    }

    /// A character back from past the far band, where nothing solves, forecasts a strand first solved after a slow
    /// frame no motion from before it left: the garment has posed twice since, and the strand not once.
    #[test]
    fn a_return_from_the_far_band_leaves_no_strand_motion_from_before_it() {
        let interval = 2;
        for from in 0..12 {
            let (pose, mut clearance) = armed_slab();
            clearance.solve_all(&mut swung(&pose, from), None);
            clearance.update(&mut swung(&pose, from + 7), 107.0, 7.0, None, SpringEntry::Seed);
            let mut without = clearance.clone();
            for strand in &mut without.strands {
                strand.previous_probes.clear();
            }
            for (frame, (ticks, span)) in [(108.0, 1.0), (110.0, 2.0), (111.0, 1.0)].into_iter().enumerate() {
                let animated = swung(&pose, from + 8 + frame as u32);
                for clearance in [&mut clearance, &mut without] {
                    clearance.update(&mut animated.clone(), ticks, span, Some(interval), SpringEntry::Seed);
                }
                for (strand, without) in clearance.strands.iter().zip(&without.strands) {
                    assert_eq!(strand.relief, without.relief, "from {from}, frame {frame}");
                }
            }
        }
    }

    /// The bounded search turns every strand bit for bit as the full search does (M6 J1d): on each tier's
    /// interval, entry, schedule and frame rate, through a reset's entry (the swap back's, as `district-fight`'s
    /// tick 1002 enters), steady solves over an animated walk, a sleep and its wake, a second reset and a
    /// settled entry, with an arm across half the strands and the shirt through the other half, every drawn
    /// pose and every strand's relief the same in every bit, and the checked arm finding no update the two
    /// differ in. No garment cell is read between a pose and its axis's refit, which keeps the bounded search's
    /// unread tiles from mattering, and it measures less than the full search.
    #[test]
    fn the_bounded_search_turns_every_strand_as_the_full_search_does() {
        for (rig, build) in
            [("slab", slab_strands as fn() -> _), ("armed", armed_slab), ("twelve", twelve_strands)]
        {
            for quality in SpringQuality::SHIPPED {
                let (pose, base) = build();
                let interval = quality.clearance.interval;
                let per_frame = if quality.entry == SpringEntry::Chain { 2 } else { 1 };
                let chain = quality.entry == SpringEntry::Chain;
                let mut arms = [ClearanceSearch::Full, ClearanceSearch::Bounded, ClearanceSearch::Checked]
                    .map(|search| {
                        let mut clearance = base.clone();
                        clearance.set_schedule(quality.clearance.schedule);
                        clearance.set_search(search);
                        clearance
                    });
                let mut measures = [ClearanceMeasures::default(); 3];
                let frames = 8 * interval.max(2) + 24;
                for frame in 0..frames {
                    let ticks = f64::from(100 + frame * per_frame);
                    let animated = swung(&pose, frame);
                    let mut drawn = [(); 3].map(|()| animated.clone());
                    let mut solved = [(0, false); 3];
                    for ((clearance, drawn), solved) in arms.iter_mut().zip(&mut drawn).zip(&mut solved) {
                        *solved = if frame == 0 || frame == frames / 2 {
                            // A reset entry: the first, and a swap back halfway.
                            clearance.reset();
                            clearance.enter(drawn, ticks, Some(interval), 0.0, chain)
                        } else if frame == frames / 4 {
                            // Asleep for a frame, then a wake.
                            clearance.sleep();
                            clearance.enter(drawn, ticks, Some(interval), 3.0, chain)
                        } else if frame == 3 * frames / 4 {
                            clearance.settle(drawn, 0.0)
                        } else {
                            clearance.update(
                                drawn,
                                ticks,
                                f64::from(per_frame),
                                Some(interval),
                                quality.entry,
                            )
                        };
                    }
                    let tier =
                        format!("{rig}, {:?} at {interval}, frame {frame}", quality.clearance.schedule);
                    let solved_by_full = solved[0];
                    assert!(solved.iter().all(|&solved| solved == solved_by_full), "{tier}: {solved:?}");
                    for (arm, (clearance, pose)) in arms.iter().zip(&drawn).enumerate().skip(1) {
                        assert!(clearance.solved_as(&arms[0]), "{tier}: arm {arm}'s strands");
                        assert!(same_pose(pose, &drawn[0]), "{tier}: arm {arm}'s pose");
                    }
                    for (clearance, measures) in arms.iter_mut().zip(&mut measures) {
                        *measures = measures.plus(clearance.take_measures());
                    }
                }
                let [full, bounded, checked] = measures;
                let tier = format!("{rig}, {:?} at {interval}", quality.clearance.schedule);
                assert_eq!(checked.search_misses, 0, "{tier}");
                assert_eq!((full.stale_reads, bounded.stale_reads), (0, 0), "{tier}");
                assert!(bounded.probe_builds <= full.probe_builds, "{tier}: {bounded:?} against {full:?}");
                // The twelve strands lie clear of everything, by no shirt: little is measured either way.
                if rig == "twelve" {
                    continue;
                }
                assert!(full.depth_reads > 0, "{tier}: {full:?}");
                assert!(bounded.probe_reads < full.probe_reads, "{tier}: {bounded:?} against {full:?}");
                if rig == "armed" {
                    assert!(bounded.limb_tests < full.limb_tests, "{tier}: {bounded:?} against {full:?}");
                }
            }
        }
    }

    /// How deep `strand` lies in the shirt and arms at `rotation`, by the solver's measure.
    fn depth_at(clearance: &mut Clearance, pose: &CharacterPose, strand: usize, rotation: Quat) -> f32 {
        let chest_from_model = pose.model()[clearance.chest].inverse();
        let held = clearance.strands[strand].clone();
        strand_probes(&held, pose.model(), chest_from_model, &mut clearance.probes).expect("a strand");
        let measures = &mut ClearanceMeasures::default();
        penetration(
            rotation,
            &mut clearance.garment,
            &LimbBins::new(&clearance.posed_limbs, false),
            NOBODY,
            &clearance.probes,
            measures,
        )
    }

    /// The swap back's cut on each tier (M6 J1c), with six of the twelve strands through the shirt: the
    /// strands each tick solves across the cut, by the tier's interval, entry and schedule, at the frames
    /// a tier draws (a tick a frame on the desktops at 60 Hz, two on the phones at 30). Desktop-Low's first
    /// tick after the entry's solves one strand lying in across the cut, where J1b's solved two, and no
    /// tick solves more than one; the window turns the others out. Desktop-High's band solves every strand
    /// lying in on the entry's frame, as before, and Mobile-High's chain every strand. Mobile-Low's split
    /// solves half the strands lying in on the entry's frame and turns the rest out by the window, so no
    /// frame draws a strand through the shirt, as the whole chain draws none. Every strand, through the
    /// window or not, lands where a whole solve across the cut puts it.
    #[test]
    fn a_swap_back_takes_one_cut_strand_lying_in_a_tick_and_no_strand_is_drawn_through_the_shirt() {
        let (pose, rig) = slab_strands();
        let mut reference = rig.clone();
        reference.reset();
        reference.solve_all(&mut pose.clone(), None);
        let lying: Vec<usize> = (0..12)
            .filter(|&strand| depth_at(&mut reference.clone(), &pose, strand, Quat::IDENTITY) > 0.0)
            .collect();
        assert_eq!(lying, [0, 1, 2, 3, 4, 5], "the six on the left through the shirt as animated");
        for strand in 0..12 {
            let rotation = reference.strands[strand].relief.rotation;
            assert_eq!(
                depth_at(&mut reference, &pose, strand, rotation),
                0.0,
                "a whole solve turns {strand} out"
            );
        }
        let tiers = [
            ("Desktop-High", SpringQuality::DESKTOP_HIGH, 1),
            ("Desktop-Low", SpringQuality::DESKTOP_LOW, 1),
            ("Mobile-High", SpringQuality::MOBILE, 2),
            ("Mobile-Low", SpringQuality::MOBILE_LOW, 2),
        ];
        for (tier, quality, per_frame) in tiers {
            let interval = quality.clearance.interval;
            let mut clearance = rig.clone();
            clearance.set_schedule(quality.clearance.schedule);
            clearance.reset();
            // Per frame: the strands solved across the cut, those of them lying in as they held, the strands
            // the window turned, and the strands drawn through the shirt after it.
            let mut frames = Vec::new();
            let mut landed = [None; 12];
            for frame in 0..2 * interval {
                let before = clearance.clone();
                let mut drawn = pose.clone();
                if frame == 0 {
                    clearance.enter(
                        &mut drawn,
                        100.0,
                        Some(interval),
                        0.0,
                        quality.entry == SpringEntry::Chain,
                    );
                } else {
                    let ticks = f64::from(100 + frame * per_frame);
                    clearance.update(&mut drawn, ticks, f64::from(per_frame), Some(interval), quality.entry);
                }
                let (mut across, mut deep, mut windowed, mut through) = (0, 0, 0, 0);
                for (strand, landed) in landed.iter_mut().enumerate() {
                    let part = Clearance::strand_part(strand);
                    let held = before.strands[strand].before_window.unwrap_or(before.strands[strand].relief);
                    let now = clearance.strands[strand].relief;
                    // Every part holds the cut from the entry on, the entry's own frame too.
                    let cut = frame == 0 || before.pending[part] >= CUT;
                    if cut && clearance.pending[part] < CUT {
                        across += 1;
                        if depth_at(&mut clearance, &pose, strand, held.rotation) > 0.0 {
                            deep += 1;
                        }
                        *landed = Some(now);
                    } else if clearance.pending[part] >= CUT && now != before.strands[strand].relief {
                        windowed += 1;
                    }
                    if depth_at(&mut clearance, &pose, strand, now.rotation) > 0.0 {
                        through += 1;
                    }
                }
                frames.push((across, deep, windowed, through));
            }
            for (strand, landed) in landed.iter().enumerate() {
                let landed =
                    landed.unwrap_or_else(|| panic!("{tier}: strand {strand} never solved across the cut"));
                assert_eq!(
                    landed, reference.strands[strand].relief,
                    "{tier}: strand {strand} as across the cut"
                );
            }
            match tier {
                "Desktop-Low" => {
                    // The garment on the cut's frame, its strands drawn as animated (J1's look); then one strand
                    // lying in a tick across the cut, the window turning the other five out on the first.
                    assert_eq!(frames[0], (0, 0, 0, 6), "{tier}: {frames:?}");
                    assert_eq!(frames[1], (2, 1, 5, 0), "{tier}: {frames:?}");
                    assert!(frames.iter().all(|&(_, deep, _, _)| deep <= 1), "{tier}: {frames:?}");
                    assert!(frames[1..].iter().all(|&(.., through)| through == 0), "{tier}: {frames:?}");
                }
                "Desktop-High" => {
                    assert_eq!(
                        frames[0].1, 6,
                        "{tier}: every strand lying in on the cut's frame: {frames:?}"
                    );
                    assert!(frames.iter().all(|&(.., through)| through == 0), "{tier}: {frames:?}");
                }
                "Mobile-High" => {
                    assert_eq!(frames[0], (12, 6, 0, 0), "{tier}: the whole chain: {frames:?}");
                }
                _ => {
                    // Half the chain's strands lying in on the entry's frame, the window turning the rest out,
                    // then those across the cut on the next frame.
                    assert_eq!(frames[0].1, 3, "{tier}: {frames:?}");
                    assert_eq!(frames[0].2, 3, "{tier}: {frames:?}");
                    assert_eq!(
                        frames[0].0 + frames[1].0,
                        12,
                        "{tier}: the chain over two frames: {frames:?}"
                    );
                    assert_eq!(frames[1].1, 3, "{tier}: {frames:?}");
                    assert!(frames.iter().all(|&(.., through)| through == 0), "{tier}: {frames:?}");
                }
            }
        }
    }
}
