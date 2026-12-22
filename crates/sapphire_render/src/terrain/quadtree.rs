//! The CDLOD quadtree on the CPU (see the [module docs](super#the-quadtree-quadtree)): each node's box, a
//! view's choice of patches, and the morph the vertex stage applies, as a model `shaders/terrain.wgsl` is held
//! to.

use sapphire_math::{Aabb, Frustum, Vec3A};

use super::{GpuTerrain, MAX_LEVELS, TerrainError, TerrainSettings, TerrainShape, WHOLE};
use crate::shadows::region::CasterRegion;

/// One patch a view draws: a node at its level, whole or some of its quarters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Patch {
    /// 0 the finest.
    pub level: u8,
    /// Which quarters it draws: [`WHOLE`], or the bits `1 << (z × 2 + x)` of the quarters its finer children
    /// don't.
    pub quarters: u8,
    /// The node's −X −Z sample, from the terrain's corner: a multiple of `patch × 2^level`.
    pub base: [u32; 2],
}

/// A view's patches for a frame, kept between frames so a walk allocates only as it grows.
#[derive(Clone, Debug, Default)]
pub struct Selection {
    patches: Vec<Patch>,
    by_level: [u32; MAX_LEVELS],
}

impl Selection {
    /// The patches, in the order the walk met them: depth first, each node's quarters `(0, 0)`, `(1, 0)`,
    /// `(0, 1)`, `(1, 1)`.
    #[must_use]
    pub fn patches(&self) -> &[Patch] {
        &self.patches
    }

    /// How many patches at each level, a node's quarters counting as one patch.
    #[must_use]
    pub fn by_level(&self) -> [u32; MAX_LEVELS] {
        self.by_level
    }

    fn clear(&mut self) {
        self.patches.clear();
        self.by_level = [0; MAX_LEVELS];
    }

    fn push(&mut self, patch: Patch) {
        self.by_level[usize::from(patch.level)] += 1;
        self.patches.push(patch);
    }
}

/// A raw height span, `[least, most]`; a node over no ground has `least > most`.
type Span = [u16; 2];

const EMPTY: Span = [u16::MAX, 0];

/// A terrain's nodes, every level's, by the heights each spans (see the [module docs](super)).
#[derive(Clone, Debug)]
pub struct Quadtree {
    shape: TerrainShape,
    settings: TerrainSettings,
    /// Roots along X and Z: as many top-level patches as cover the terrain from its corner.
    roots: [u32; 2],
    /// Each level's nodes' height spans, row after row along +Z, each row along +X: `roots × 2^(top −
    /// level)` a side.
    spans: Vec<Vec<Span>>,
}

impl Quadtree {
    /// The nodes over `shape`'s tiles: `tile(cell)` is the heights of the cell `cell` cells from its first
    /// (`side × side`, row after row along +Z), for every cell of its rectangle.
    pub fn new<'a>(
        shape: TerrainShape,
        settings: TerrainSettings,
        tile: impl Fn([u32; 2]) -> &'a [u16],
    ) -> Result<Self, TerrainError> {
        shape.validate()?;
        settings.validate().map_err(|(field, problem)| TerrainError::Settings { field, problem })?;
        let side = shape.side();
        for z in 0..shape.cells[1] {
            for x in 0..shape.cells[0] {
                let found = tile([x, z]).len();
                if found != (side * side) as usize {
                    let [cx, cz] = [shape.first[0] + x as i32, shape.first[1] + z as i32];
                    return Err(TerrainError::Tile { x: cx, z: cz, found, expected: (side * side) as usize });
                }
            }
        }
        let top = settings.levels - 1;
        let samples = shape.samples();
        // A root reaches `patch × 2^top` samples; the terrain's last sample must lie within the roots.
        let root = settings.patch << top;
        let roots = samples.map(|samples| (samples - 1).div_ceil(root).max(1));
        let spans = (0..=top)
            .map(|level| vec![EMPTY; ((roots[0] * roots[1]) as usize) << (2 * (top - level))])
            .collect();
        let mut tree = Self { shape, settings, roots, spans };
        tree.refresh([0, 0], samples.map(|samples| samples - 1), tile);
        Ok(tree)
    }

    /// Works out again the spans of every node whose samples meet samples `from` to `to` (both included, from the
    /// terrain's corner), from the tiles as `tile` gives them now: what an edit of a tile's heights changes (M6 W14b),
    /// its leaves read again and their parents met again, level by level.
    pub fn refresh<'a>(&mut self, from: [u32; 2], to: [u32; 2], tile: impl Fn([u32; 2]) -> &'a [u16]) {
        let (shape, patch, top) = (self.shape, self.settings.patch, self.top());
        let (side, samples) = (shape.side(), shape.samples());
        let height = |sample: [u32; 2]| {
            let (cell, local) = shape.locate(sample);
            tile(cell)[(local[1] * side + local[0]) as usize]
        };
        let leaves = self.roots.map(|roots| roots << top);
        // A leaf's samples are its closed square's: its +X and +Z edges are its neighbours' too, so a sample on a
        // leaf's edge is in two of them.
        let first = [0, 1].map(|axis| from[axis].saturating_sub(patch).div_ceil(patch));
        let last = [0, 1].map(|axis| (to[axis] / patch).min(leaves[axis] - 1));
        for nz in first[1]..=last[1] {
            for nx in first[0]..=last[0] {
                let start = [nx, nz].map(|n| n * patch);
                if start[0] >= samples[0] || start[1] >= samples[1] {
                    continue;
                }
                let end = [0, 1].map(|axis| (start[axis] + patch).min(samples[axis] - 1));
                let mut span = EMPTY;
                for j in start[1]..=end[1] {
                    for i in start[0]..=end[0] {
                        let value = height([i, j]);
                        span = [span[0].min(value), span[1].max(value)];
                    }
                }
                self.spans[0][(nz * leaves[0] + nx) as usize] = span;
            }
        }
        for level in 1..=top {
            let across = leaves.map(|leaves| leaves >> level);
            let below_across = across[0] * 2;
            let (lower, upper) = self.spans.split_at_mut(level as usize);
            let (below, nodes) = (&lower[level as usize - 1], &mut upper[0]);
            for nz in first[1] >> level..=last[1] >> level {
                for nx in first[0] >> level..=last[0] >> level {
                    let mut span = EMPTY;
                    for [cx, cz] in [[0, 0], [1, 0], [0, 1], [1, 1]] {
                        let child = below[((nz * 2 + cz) * below_across + nx * 2 + cx) as usize];
                        span = [span[0].min(child[0]), span[1].max(child[1])];
                    }
                    nodes[(nz * across[0] + nx) as usize] = span;
                }
            }
        }
    }

    #[must_use]
    pub fn shape(&self) -> &TerrainShape {
        &self.shape
    }

    #[must_use]
    pub fn settings(&self) -> &TerrainSettings {
        &self.settings
    }

    /// The top level, whose patches are the roots.
    #[must_use]
    pub fn top(&self) -> u32 {
        self.settings.levels - 1
    }

    /// Level `level`'s range, in metres.
    #[must_use]
    pub fn range(&self, level: u32) -> f32 {
        self.settings.range(self.shape.spacing, level)
    }

    /// How far a level-`level` vertex has slid toward the next level's grid, 0 to 1, at `distance` metres
    /// (horizontal) from the eye: 0 until the last [`TerrainSettings::morph`] of its range, 1 from its end.
    /// The top level never morphs: no level is coarser.
    #[must_use]
    pub fn morph(&self, level: u32, distance: f32) -> f32 {
        if level >= self.top() {
            return 0.0;
        }
        let [start, end] = self.morph_span(level);
        ((distance - start) / (end - start)).clamp(0.0, 1.0)
    }

    /// Where level `level`'s morph starts and ends, in metres: the last [`TerrainSettings::morph`] of its range.
    fn morph_span(&self, level: u32) -> [f32; 2] {
        let end = self.range(level);
        [end * (1.0 - self.settings.morph), end]
    }

    /// A view's terrain for the vertex stage, its eye at `eye` (`[x, z]`).
    #[must_use]
    pub(crate) fn gpu(&self, eye: [f32; 2]) -> GpuTerrain {
        let mut ranges = [[0.0; 4]; MAX_LEVELS];
        for (level, range) in ranges.iter_mut().enumerate().take(self.settings.levels as usize) {
            let [start, end] = self.morph_span(level as u32);
            *range = [start, end, 0.0, 0.0];
        }
        GpuTerrain {
            corner: self.shape.corner(),
            eye,
            last: self.shape.samples().map(|samples| samples - 1),
            spacing: self.shape.spacing,
            top: self.top(),
            heights: [self.shape.height_min, self.shape.height_max],
            lists: [0; 2],
            ranges,
        }
    }

    /// The vertex `grid` (`0..=patch` along X and Z) of `patch` as the vertex stage stands it, for an eye at
    /// `eye` (`[x, z]`): its sample from the terrain's corner, slid by the morph, and its height on the finer
    /// level's own surface at the point it slid to, `height(sample)` reading a sample's metres. A vertex past
    /// the terrain's far edge stands on that edge. In metres, `[x, y, z]`.
    #[must_use]
    pub fn vertex(
        &self,
        patch: &Patch,
        grid: [u32; 2],
        eye: [f32; 2],
        height: impl Fn([u32; 2]) -> f32,
    ) -> [f32; 3] {
        let level = u32::from(patch.level);
        let step = 1u32 << level;
        let corner = self.shape.corner();
        let spacing = self.shape.spacing;
        let sample = [0, 1].map(|axis| patch.base[axis] + grid[axis] * step);
        let at = [0, 1].map(|axis| corner[axis] + sample[axis] as f32 * spacing);
        let distance = ((at[0] - eye[0]).powi(2) + (at[1] - eye[1]).powi(2)).sqrt();
        let k = self.morph(level, distance);
        let last = self.shape.samples().map(|samples| samples - 1);
        // Each axis slides only where the vertex is odd on its level's grid: toward its −X or −Z neighbour.
        let odd = grid.map(|g| g % 2 == 1);
        let from = [0, 1].map(|axis| sample[axis].min(last[axis]));
        let to =
            [0, 1].map(|axis| if odd[axis] { (sample[axis] - step).min(last[axis]) } else { from[axis] });
        // `a × (1 − k) + b × k`, never `a + (b − a) × k`: exactly `a` at 0 and `b` at 1, fused or not, so a
        // morphed border meets its coarser neighbour bit for bit.
        let lerp = |a: f32, b: f32| a * (1.0 - k) + b * k;
        let y = lerp(height(from), height(to));
        let slid = [0, 1].map(|axis| lerp(from[axis] as f32, to[axis] as f32));
        [corner[0] + slid[0] * spacing, y, corner[1] + slid[1] * spacing]
    }

    /// A height's metres: `min + value × (max − min) / 65,535` in `f64`, narrowed once, as
    /// `sapphire_zone::terrain::metres` decodes it.
    #[must_use]
    pub fn metres(&self, value: u16) -> f32 {
        let (min, max) = (f64::from(self.shape.height_min), f64::from(self.shape.height_max));
        (min + f64::from(value) * (max - min) / f64::from(u16::MAX)) as f32
    }

    /// The patches a view at `eye` (world `[x, y, z]`) draws, into `out`: within `frustum` if it has one,
    /// and none finer than level `finest` (0 for the main view; a far cascade's coarser).
    pub fn select(&self, eye: [f32; 3], frustum: Option<&Frustum>, finest: u32, out: &mut Selection) {
        self.select_within(eye, frustum, None, finest, out);
    }

    /// [`Self::select`], a shadow cascade's patches also only where they meet `region`, the receivers in view (M6
    /// S1g): a node whose box's sphere misses it is left out with all it holds. The patches left choose their levels
    /// by the eye alone, as before.
    pub(crate) fn select_within(
        &self,
        eye: [f32; 3],
        frustum: Option<&Frustum>,
        region: Option<CasterRegion<'_>>,
        finest: u32,
        out: &mut Selection,
    ) {
        out.clear();
        let finest = finest.min(self.top());
        let top = self.top();
        let walk = Walk { tree: self, eye: [eye[0], eye[2]], frustum, region, finest };
        for nz in 0..self.roots[1] {
            for nx in 0..self.roots[0] {
                walk.node(top, [nx, nz], out);
            }
        }
    }

    /// The heights, in metres, that the level-`level` node whose −X −Z sample is `base` spans, if it stands over
    /// any ground: what its patches' vertices stand within, however they morph.
    pub(crate) fn heights(&self, level: u32, base: [u32; 2]) -> Option<[f32; 2]> {
        let node = base.map(|base| base / (self.settings.patch << level));
        self.span(level, node).map(|[least, most]| [self.metres(least), self.metres(most)])
    }

    /// A node's height span, if it stands over any ground.
    fn span(&self, level: u32, node: [u32; 2]) -> Option<Span> {
        let across = self.roots[0] << (self.top() - level);
        let span = self.spans[level as usize][(node[1] * across + node[0]) as usize];
        (span[0] <= span[1]).then_some(span)
    }
}

/// One view's walk of the tree.
struct Walk<'a> {
    tree: &'a Quadtree,
    eye: [f32; 2],
    frustum: Option<&'a Frustum>,
    region: Option<CasterRegion<'a>>,
    finest: u32,
}

impl Walk<'_> {
    /// Draws node `node` of level `level`, or its children and the quarters they leave; false, drawing
    /// nothing, when it lies beyond its level's range, for its parent to draw.
    fn node(&self, level: u32, node: [u32; 2], out: &mut Selection) -> bool {
        let tree = self.tree;
        let Some(span) = tree.span(level, node) else { return true };
        let shape = &tree.shape;
        let samples = tree.settings.patch << level;
        let base = node.map(|n| n * samples);
        let corner = shape.corner();
        let low = [0, 1].map(|axis| corner[axis] + base[axis] as f32 * shape.spacing);
        let size = samples as f32 * shape.spacing;
        let distance = {
            let gap =
                |axis: usize| (low[axis] - self.eye[axis]).max(self.eye[axis] - (low[axis] + size)).max(0.0);
            (gap(0).powi(2) + gap(1).powi(2)).sqrt()
        };
        if level < tree.top() && distance > tree.range(level) {
            return false;
        }
        if let Some(frustum) = self.frustum {
            let bounds = Aabb {
                min: Vec3A::new(low[0], tree.metres(span[0]), low[1]),
                max: Vec3A::new(low[0] + size, tree.metres(span[1]), low[1] + size),
            };
            if !frustum.intersects_aabb(&bounds) {
                return true;
            }
        }
        if let Some(region) = self.region {
            let least = glam::Vec3::new(low[0], tree.metres(span[0]), low[1]);
            let most = glam::Vec3::new(low[0] + size, tree.metres(span[1]), low[1] + size);
            let sphere =
                crate::bounds::Sphere { center: (least + most) * 0.5, radius: (most - least).length() * 0.5 };
            if !region.meets(&sphere) {
                return true;
            }
        }
        let level8 = level as u8;
        if level <= self.finest || distance > tree.range(level - 1) {
            out.push(Patch { level: level8, quarters: WHOLE, base });
            return true;
        }
        let mut quarters = 0;
        for (bit, [x, z]) in [[0, 0], [1, 0], [0, 1], [1, 1]].into_iter().enumerate() {
            if !self.node(level - 1, [node[0] * 2 + x, node[1] * 2 + z], out) {
                quarters |= 1 << bit;
            }
        }
        if quarters != 0 {
            out.push(Patch { level: level8, quarters, base });
        }
        true
    }
}
