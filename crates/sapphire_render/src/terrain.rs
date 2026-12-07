//! Terrain's drawing (M6 W13a, spec §5.21): a zone's height field drawn as a CDLOD quadtree, one patch mesh
//! instanced by level, its heights read from fixed-size pages.
//!
//! The cooked terrain is `sapphire_zone::terrain`'s: a tile a cell at this cook's spacing (1 m on the desktops,
//! 2 m on the phones), each a square of 16-bit heights and a control map, its edge samples shared with its
//! neighbours'. Every square is cut on one diagonal, from its −X −Z sample to its +X +Z sample
//! (`SQUARE_TRIANGLES`), which the collision world and the navmesh cut by too, so the ground draws where a
//! body stands.
//!
//! # The quadtree ([`Quadtree`])
//!
//! A patch is [`TerrainSettings::patch`] squares a side. At level 0 a square is a sample apart; each level up
//! doubles it, so a level-`L` patch is `patch × spacing × 2^L` metres a side and its vertices fall on every
//! `2^L`th sample. The roots are the top level's patches, laid from the terrain's −X −Z corner over its whole
//! rectangle. Each level has a range, `near × patch × spacing × 2^L` metres ([`TerrainSettings::range`]): a
//! view draws a node whole at its level unless it reaches within the next finer level's range, where it draws
//! each of its children that reach within it at their level and the quarters of itself that don't at its own
//! ([`Patch::quarters`]). A node beyond its own range is its parent's to draw; the top level draws whatever
//! reaches it. Distances are horizontal, from the eye to a node's rectangle, so a level depends on where the
//! eye stands over the ground and never on its heights. A view culls whole nodes by their boxes (the heights a
//! node's samples span); a view may also ask for no level finer than one it names ([`Quadtree::select`]'s
//! `finest`), as a far shadow cascade does.
//!
//! # The morph, and why nothing cracks or pops
//!
//! Over the last [`TerrainSettings::morph`] of its range a level's vertices slide onto the next level's grid
//! ([`Quadtree::morph`]): an odd vertex moves toward its −X or −Z neighbour, so at the range's end every
//! odd vertex lies on an even one, the squares fold into the next level's squares, on the same diagonal, and
//! the patch is exactly the next level's mesh. A vertex's height is the finer level's own surface at the point
//! it slid to (its two samples' heights, lerped along the edge or the diagonal it slides on), so a morph changes
//! only how the ground is cut, never where it is. [`TerrainSettings::validate`] holds the ranges far enough
//! apart (`near ≥ 2√2 / (1 − 2 morph)` patches) that two things hold everywhere:
//!
//! - **No crack:** where a level-`L` patch meets a level-`L+1` one, the shared edge lies beyond `L`'s range
//!   (the coarser side reached it only because that quarter is outside the range), so the finer side has
//!   morphed whole; and it lies within `L`'s range plus a level-`L` node's diagonal, short of where the coarser
//!   side starts to morph. Both sides stand the same vertices on the same samples, bit for bit: every position
//!   is a whole number of samples from the terrain's corner, and every height a lerp of the same two decoded
//!   heights by `k = 1` or `0`.
//! - **No pop:** a node splits when its rectangle comes within the next finer level's range, at which moment
//!   every one of its points is beyond that range, so its children have morphed whole into their parent's
//!   mesh, and within the range plus its own diagonal, short of where it would start to morph itself. A split
//!   or a merge draws exactly the surface the frame before drew, so the choice needs no hysteresis. Normals
//!   morph with the positions, from the level's own (a step either side) to the parent's at the sample a vertex
//!   slides to (two steps, read as the parent reads them), so neither a split nor a level's border changes a
//!   shade.
//!
//! # Pages ([`Pages`])
//!
//! Levels below [`TerrainSettings::coarse_level`] read a tile's own heights, uploaded as a page, a tile each:
//! a page holds every tile within [`Pages::reach`] of the eye (the coarse level's finer neighbour's range and
//! its node's diagonal, and a sample for the normals), and gives one back only past a quarter more
//! ([`PAGE_RETURN`]), so an eye walking a cell's edge doesn't upload it every other frame. The levels from
//! `coarse_level` up read one map of the whole terrain at their own step, every `2^coarse_level`th sample,
//! which is their every vertex: a coarse map is the same samples, so a level that reads it meets one that reads
//! pages on the same heights. A zone's page budget ([`TerrainSettings::pages`]) is checked against the most
//! tiles its cells can bring within reach at once ([`Pages::needed`]), so a view never lacks a page.
//!
//! What W13a leaves to W13b: the blend across a control map's neighbours, the slope rule, the macro tint and
//! holes (the alpha-tested variant). Nothing here enters the simulation.

mod draw;
mod pages;
mod quadtree;

use bevy_reflect::Reflect;
use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};

#[cfg(test)]
pub(crate) use self::draw::GpuTerrainDraw;
pub(crate) use self::draw::{INSTANCE_LAYOUT, TerrainDraw, TerrainGpu};
pub use self::draw::{MAX_LAYERS, SQUARE_TRIANGLES, TerrainFrame, TerrainTile, TerrainTiles};
pub use self::pages::{NO_PAGE, PAGE_RETURN, Pages};
pub use self::quadtree::{Patch, Quadtree, Selection};

/// The most levels a quadtree may have: a root of a 16-square patch at 1 m is 2 km a side at this many.
pub const MAX_LEVELS: usize = 8;

/// The quarters of a node, as [`Patch::quarters`]' bits: `1 << (z × 2 + x)` for the quarter at `(x, z)`.
pub const WHOLE: u8 = 0b1111;

/// How a tier draws terrain (`tiers.ron`'s `terrain`; see the [module docs](self)).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
#[serde(default)]
pub struct TerrainSettings {
    /// Squares a patch has a side: a power of two from 4 to 64.
    pub patch: u32,
    /// The finest level's range, in its patches' sides: at least `2√2 / (1 − 2 × morph)`.
    pub near: f32,
    /// How many levels: 1 to [`MAX_LEVELS`]. The top level's patches are the roots.
    pub levels: u32,
    /// The share of each level's range its vertices morph over toward the next level's grid: above 0 and
    /// below a half.
    pub morph: f32,
    /// The first level that reads the coarse map rather than pages: 1 to `levels`, `levels` for none.
    pub coarse_level: u32,
    /// The most tiles resident as pages at once: a zone gets as many slots as its cells can bring within an
    /// eye's reach ([`Pages::needed`]), refused past this.
    pub pages: u32,
}

/// Settings compare whole (`RenderSettings` is `Eq`): `near` and `morph` are finite where they're used
/// ([`TerrainSettings::validate`]), where `==` is an equivalence.
impl Eq for TerrainSettings {}

impl Default for TerrainSettings {
    /// The desktop tiers': 16-square patches, the finest level out to five patches (80 m at 1 m), seven
    /// levels, a fifth of each range to morph over, and pages for levels 0 and 1, at most 512 of them.
    fn default() -> Self {
        Self { patch: 16, near: 5.0, levels: 7, morph: 0.2, coarse_level: 2, pages: 512 }
    }
}

impl TerrainSettings {
    /// Checks every knob is in its range, returning the field and what is wrong.
    pub fn validate(&self) -> Result<(), (&'static str, &'static str)> {
        if !self.patch.is_power_of_two() || !(4..=64).contains(&self.patch) {
            return Err(("terrain.patch", "must be a power of two from 4 to 64"));
        }
        if !(1..=MAX_LEVELS as u32).contains(&self.levels) {
            return Err(("terrain.levels", "must be within 1..=8"));
        }
        if !(self.morph > 0.0 && self.morph < 0.5) {
            return Err(("terrain.morph", "must be above 0 and below 0.5"));
        }
        if !(self.near.is_finite() && self.near >= Self::least_near(self.morph)) {
            return Err((
                "terrain.near",
                "must be at least 2√2 / (1 − 2 × morph) patches, or a level's border could crack or pop",
            ));
        }
        if !(1..=self.levels).contains(&self.coarse_level) {
            return Err(("terrain.coarse_level", "must be within 1..=levels"));
        }
        if self.pages == 0 {
            return Err(("terrain.pages", "must be at least 1"));
        }
        Ok(())
    }

    /// The least [`Self::near`] that keeps every border whole for `morph` (see the
    /// [module docs](self#the-morph-and-why-nothing-cracks-or-pops)): a node reaches its parent's morph only
    /// past its range and two of its own diagonals.
    #[must_use]
    pub fn least_near(morph: f32) -> f32 {
        2.0 * std::f32::consts::SQRT_2 / (1.0 - 2.0 * morph)
    }

    /// A level-`level` patch's side in metres, at `spacing` metres a sample.
    #[must_use]
    pub fn side(&self, spacing: f32, level: u32) -> f32 {
        self.patch as f32 * spacing * (1u32 << level) as f32
    }

    /// Level `level`'s range in metres, at `spacing` metres a sample.
    #[must_use]
    pub fn range(&self, spacing: f32, level: u32) -> f32 {
        self.near * self.side(spacing, level)
    }
}

/// Where a zone's terrain lies, in the renderer's terms: the rectangle of cells its tiles cover, at this
/// cook's spacing, and the heights a tile's 16 bits span.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainShape {
    /// The −X −Z cell, `[x, z]`.
    pub first: [i32; 2],
    /// Cells along X and Z.
    pub cells: [u32; 2],
    /// A cell's side, in metres.
    pub cell_size: f32,
    /// Between this cook's samples, in metres: 1 on the desktops, 2 on the phones.
    pub spacing: f32,
    /// What a height of 0 is, in metres.
    pub height_min: f32,
    /// What a height of 65,535 is.
    pub height_max: f32,
}

impl TerrainShape {
    /// A tile's samples a side.
    #[must_use]
    pub fn side(&self) -> u32 {
        (self.cell_size / self.spacing) as u32 + 1
    }

    /// The −X −Z corner in metres, `[x, z]`.
    #[must_use]
    pub fn corner(&self) -> [f32; 2] {
        self.first.map(|cell| cell as f32 * self.cell_size)
    }

    /// Samples along X and Z from the corner to the far edge, both included.
    #[must_use]
    pub fn samples(&self) -> [u32; 2] {
        self.cells.map(|cells| cells * (self.side() - 1) + 1)
    }

    /// The far +X +Z corner in metres.
    #[must_use]
    pub fn far(&self) -> [f32; 2] {
        let corner = self.corner();
        [0, 1].map(|axis| corner[axis] + self.cells[axis] as f32 * self.cell_size)
    }

    /// Where the terrain's sample `[i, j]` (from its corner, both below [`Self::samples`]) is in its tiles: the
    /// cell, as an offset from [`Self::first`], and the sample in that cell's tile. A sample on an edge two
    /// tiles share is read from the −X or −Z one: its +X or +Z edge, the same heights.
    #[must_use]
    pub fn locate(&self, sample: [u32; 2]) -> ([u32; 2], [u32; 2]) {
        let squares = self.side() - 1;
        let cell = [0, 1].map(|axis| (sample[axis].saturating_sub(1) / squares).min(self.cells[axis] - 1));
        let local = [0, 1].map(|axis| sample[axis] - cell[axis] * squares);
        (cell, local)
    }

    /// Checks what the quadtree and the pages lean on: at least a cell, a whole number of samples a cell, a
    /// real range.
    pub fn validate(&self) -> Result<(), TerrainError> {
        let steps = self.cell_size / self.spacing;
        let real = self.spacing > 0.0 && steps.fract() == 0.0 && (2.0..=4096.0).contains(&steps);
        // Written so a NaN end is refused too.
        let ordered = self.height_min < self.height_max;
        if !real || self.cells.contains(&0) || !ordered {
            return Err(TerrainError::Shape(*self));
        }
        Ok(())
    }
}

/// Terrain the renderer can't draw.
#[derive(Debug, thiserror::Error)]
pub enum TerrainError {
    /// Its shape isn't a terrain's.
    #[error("terrain shape {0:?} isn't whole cells of whole samples over a real range")]
    Shape(TerrainShape),
    /// Settings out of range.
    #[error("terrain setting `{field}` {problem}")]
    Settings { field: &'static str, problem: &'static str },
    /// A tile's heights aren't its side's.
    #[error("cell ({x}, {z})'s tile holds {found} heights, not its side's {expected}")]
    Tile { x: i32, z: i32, found: usize, expected: usize },
    /// Not a tile a cell.
    #[error("the terrain has {found} tiles for its {expected} cells")]
    Tiles { found: usize, expected: usize },
    /// No layer colours, or more than the control map can name.
    #[error("the terrain has {0} layers, not 1 to 8")]
    Layers(usize),
    /// More than the device's textures hold.
    #[error(
        "the device's textures can't hold the terrain's {slots} pages, its {coarse:?} coarse map or its {cells:?} cells"
    )]
    Device { slots: u32, coarse: [u32; 2], cells: [u32; 2] },
    /// The tier's pages can't hold what an eye can reach on this zone's cells.
    #[error(
        "the tier's {budget} terrain pages can't hold the {needed} tiles of {cell_size} m within an eye's reach"
    )]
    Pages { budget: u32, needed: u32, cell_size: f32 },
}

/// A view's terrain as the vertex stage reads it (WGSL `TerrainUniforms` in `shaders/terrain.wgsl`, 176
/// bytes): the terrain's corner, the eye, the last sample, the spacing, the top level, the height range and
/// each level's morph.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuTerrain {
    pub corner: [f32; 2],
    pub eye: [f32; 2],
    pub last: [u32; 2],
    pub spacing: f32,
    pub top: u32,
    pub heights: [f32; 2],
    pub pad: [u32; 2],
    /// Each level's morph, `[start, end, 0, 0]` in metres; zero past the top level.
    pub ranges: [[f32; 4]; MAX_LEVELS],
}

/// What terrain drew in a frame (R9): patches by level and the pages the main view read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TerrainStats {
    /// The main view's patches at each level, a quarter counting as a patch.
    pub patches: [u32; MAX_LEVELS],
    /// The shadow cascades' patches, every cascade's added up, a quarter counting as a patch.
    pub cast_patches: u32,
    /// Tiles resident as pages.
    pub pages_resident: u32,
    /// Pages uploaded this frame.
    pub pages_uploaded: u32,
    /// The quadtree's walks, the main view's and the cascades', in microseconds.
    pub quadtree_us: u32,
    /// What it holds on the GPU (the page array, the coarse map, the page table, the instance, index and uniform
    /// buffers) and on the CPU (every tile's heights and control words, [`TerrainTiles`]), in bytes: the memory
    /// ledger's terrain rows.
    pub gpu_bytes: u64,
    pub cpu_bytes: u64,
}

impl TerrainStats {
    /// Every patch drawn, at every level.
    #[must_use]
    pub fn patches_drawn(&self) -> u32 {
        self.patches.iter().sum()
    }
}

#[cfg(test)]
mod draw_tests;
#[cfg(test)]
mod gpu_tests;
#[cfg(test)]
mod tests;
