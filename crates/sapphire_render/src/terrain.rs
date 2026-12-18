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
//! its node's diagonal, and past it a step for the normals or 4 m for the slope rule, whichever is wider), and
//! gives one back only past a quarter more
//! ([`PAGE_RETURN`]), so an eye walking a cell's edge doesn't upload it every other frame. The levels from
//! `coarse_level` up read one map of the whole terrain at their own step, every `2^coarse_level`th sample,
//! which is their every vertex: a coarse map is the same samples, so a level that reads it meets one that reads
//! pages on the same heights. A zone's page budget ([`TerrainSettings::pages`]) is checked against the most
//! tiles its cells can bring within reach at once ([`Pages::needed`]), so a view never lacks a page.
//!
//! # The look (M6 W13b)
//!
//! Every terrain pipeline binds the layers' textures as two arrays, the albedos and the normal maps, a layer a
//! slice ([`TerrainLook`]): copied whole from the layer table's cooked textures, mips and all, never streamed, so
//! the streamer never meets them. A tier holds at most [`TerrainSettings::layers`] of them; a table with more
//! draws each layer past them as its Mobile-Low stand-in. The page and coarse-map texels carry the control map's
//! layers and blend, the tint and the hole bit, so the fragment stage blends a pixel's square from its four
//! corners (`terrain_draw.wgsl`'s `terrain_ground`): each corner's base and overlay layers by its distance and
//! its blend, at a point the noise moves in metres before its square is picked (M6 Z3: moved within the square, the
//! weights stepped at every sample line), the slope rule's layer laid over steep ground, then the two layers that weigh
//! most met at a sharp height threshold, their albedos' luminance and the material's bias a layer as their
//! heights, so an edge reads painted, not smeared. The terrain material ([`TerrainLook::params`],
//! `sapphire_assets::material::TerrainParams`) holds every parameter. Nothing here enters the simulation.
//!
//! # Edits (M6 W14b)
//!
//! A tile edited in place ([`Renderer::edit_terrain`](crate::Renderer::edit_terrain): a brush's strokes, pushed to a
//! running game) replaces that tile's samples on the CPU and writes only what reads them: its rectangle of the coarse
//! map ([`TerrainFrame::coarse_rect`]: every texel standing on one of its samples or whose square meets one of its
//! squares) and its page, if one holds it; the quadtree's spans over it and its holes' bounds are worked out again.
//! The textures, the layers' arrays and the pipelines stay as they are, so an edit builds nothing. Every tile holding
//! a changed shared edge comes in the same edit (W14's strokes write each), so the seams hold.
//!
//! **Holes.** A square is a hole where its −X −Z sample's control word has the hole bit, as the simulation's
//! field keys it. Each view's quarters are laid out in two lists, those whose ground meets no tile's holes'
//! bounds and those that do ([`TerrainFrame`]), and every terrain pipeline comes with an alpha-tested variant
//! the second list draws through, discarding where the pixel's square is a hole: the main pass's, its `Equal`
//! twin's, the scene prepass's and the caster's. So the plain pipelines keep early depth, and a terrain with no
//! hole draws nothing through the variants. The cut is exact against the field wherever the tile's page is
//! resident, as it is wherever the finest levels draw; past the pages it reads the coarse map's square.

mod draw;
mod lights;
mod pages;
mod quadtree;

use bevy_reflect::Reflect;
use bytemuck::{Pod, Zeroable};
use serde::{Deserialize, Serialize};

#[cfg(test)]
pub(crate) use self::draw::{GpuTerrainDraw, HOLE_BIT, QuarterInstance};
pub(crate) use self::draw::{INSTANCE_LAYOUT, TerrainDraw, TerrainGpu};
pub use self::draw::{
    LayerTextures, MAX_LAYERS, SQUARE_TRIANGLES, TerrainFrame, TerrainLook, TerrainTile, TerrainTiles,
};
pub use self::pages::{NO_PAGE, PAGE_RETURN, Pages};
pub use self::quadtree::{Patch, Quadtree, Selection};

/// The most levels a quadtree may have: a root of a 16-square patch at 1 m is 2 km a side at this many.
pub const MAX_LEVELS: usize = 8;

/// The layers a stand-in may be (`sapphire_zone::terrain::MOBILE_LOW_LAYERS`): the fewest a tier holds.
pub const LOW_LAYERS: usize = 4;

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
    /// The most layers the look's arrays hold, 4 to [`MAX_LAYERS`] (M6 W13b): a table with more draws each layer
    /// past them as its Mobile-Low stand-in. 8 on every tier but Mobile-Low's 4.
    pub layers: u32,
    /// Whether noise moves the edge where two layers meet (the material's `blend.noise`).
    pub noise: bool,
    /// Whether the layers' normal maps tilt the ground's normal.
    pub normal_maps: bool,
    /// Whether the slope rule's layer is seen side-on on steep ground too: its second sample.
    pub slope_side: bool,
    /// Whether each layer is sampled a second time, broader and turned, over its first (M6 W13c), so its repeat
    /// doesn't read as a grid across open ground; faded in from 2 to 6 of the layer's repeats from the eye, so the
    /// ground up close keeps its own texture. Off on Mobile-Low.
    pub broad: bool,
    /// Whether the slope rule reads the ground's broad slope (M6 W21): the main pass's vertex stage takes the
    /// heights 4 m either side at the levels whose own step is finer, so a cliff's facets don't saw the rule's edge;
    /// off, the rule reads each vertex's own normal, as before W21. On every tier; the `terrain-look` probe's arms.
    pub broad_slope: bool,
    /// Whether, on the per-object light path (the phones'), each quarter the main view draws takes a list of its
    /// most influential local lights, at most four, chosen as an object's are, and its pixels walk them (M6
    /// W13d); off, the ground there takes no local light. The clustered path lights it by cluster whatever this
    /// says. On every tier but Mobile-Low, which went without at M6 W13e's step (the lists over its line).
    pub object_lights: bool,
    /// The most lights a quarter's list holds with [`Self::object_lights`], 1 to 4 (M6 W13e): the ones a list of
    /// four would lead, by influence at the quarter's bound (a lamp reaching into it weighs its luminance) and the
    /// lower light index on a tie, so deterministic, though not the nearest of two equal lamps over the quarter.
    /// 4 on every tier, the most a list holds. Mobile-Low's 1 couldn't be timed (the `terrain-object-lights-cap`
    /// probe's `off` arm locked every round), so Mobile-Low dropped its lists instead ([`Self::object_lights`] off,
    /// M6 W13e); were a cap of 1 ruled in, a tie broken by distance to the bound's centre would make its one light
    /// the nearer lamp and keep a tie from flipping when the lights' order changes.
    pub object_light_cap: u32,
    /// Whether a wet frame darkens the ground where the sky reaches it (M6 W24): drawn through the covered
    /// pipelines, so only where the tier draws the weather's cover ([`crate::CoverSurfaceSettings::cover`]); a
    /// load whose weather rains builds them with the rest (`Renderer::weathers_terrain`). Off on every tier since M6
    /// W24b's step (the timed run at 2f5d48eb0 read its rise of `gpu main` against any rise), whose ground darkens
    /// through [`Self::wet_open`].
    pub wet: bool,
    /// Whether a wet frame darkens the ground without its shelter (M6 W24), in the plain pipelines: by the same
    /// porosity and share as [`Self::wet`], but read nowhere near the shelter map, so ground under a roof or a
    /// canopy darkens too. A pipeline constant alone, so no pipeline is added. Every tier's, in place of `wet`
    /// (Mobile-Low's from M6 W24, the rest's since W24b's step).
    pub wet_open: bool,
}

/// Settings compare whole (`RenderSettings` is `Eq`): `near` and `morph` are finite where they're used
/// ([`TerrainSettings::validate`]), where `==` is an equivalence.
impl Eq for TerrainSettings {}

impl Default for TerrainSettings {
    /// The desktop tiers': 16-square patches, the finest level out to five patches (80 m at 1 m), seven
    /// levels, a fifth of each range to morph over, and pages for levels 0 and 1, at most 512 of them; the look
    /// whole, eight layers with noise, normal maps, the slope rule's second sample and the broader sample;
    /// local lights by quarter on the per-object path, four a quarter; and the rain's wet without shelter
    /// ([`Self::wet_open`]), not the covered one, as every tier draws since M6 W24b's step (M6 W24c).
    fn default() -> Self {
        Self {
            patch: 16,
            near: 5.0,
            levels: 7,
            morph: 0.2,
            coarse_level: 2,
            pages: 512,
            layers: MAX_LAYERS as u32,
            noise: true,
            normal_maps: true,
            slope_side: true,
            broad: true,
            broad_slope: true,
            object_lights: true,
            object_light_cap: 4,
            wet: false,
            wet_open: true,
        }
    }
}

/// The pipeline constants the look's tier settings set (`terrain_draw.wgsl`).
pub(crate) mod override_constant {
    pub const NOISE: &str = "TERRAIN_NOISE";
    pub const NORMAL_MAPS: &str = "TERRAIN_NORMAL_MAPS";
    pub const SIDE: &str = "TERRAIN_SIDE";
    pub const BROAD: &str = "TERRAIN_BROAD";
    pub const BROAD_SLOPE: &str = "TERRAIN_BROAD_SLOPE";
    pub const WET: &str = "TERRAIN_WET";
    pub const WET_OPEN: &str = "TERRAIN_WET_OPEN";
    /// The main pass's alpha-tested variant (`TerrainPipelines`' second of each), not a tier's.
    pub const HOLES: &str = "TERRAIN_HOLES";
    /// Each quarter walks its light list (M6 W13d): set in a second set of the main pass's pipelines, on a renderer
    /// that lists its lights by object with [`super::TerrainSettings::object_lights`]
    /// (`RenderSettings::terrain_object_lights`), drawn only on a frame with a quarter a light reaches; the
    /// clustered path's pipelines and an unlit frame's are built as before.
    pub const OBJECT_LIGHTS: &str = "TERRAIN_OBJECT_LIGHTS";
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
        if !(1..=4).contains(&self.object_light_cap) {
            return Err(("terrain.object_light_cap", "must be within 1..=4, the most a list holds"));
        }
        if self.wet && self.wet_open {
            return Err(("terrain.wet_open", "is the wet of a tier without the covered one: not with wet"));
        }
        if !(LOW_LAYERS as u32..=MAX_LAYERS as u32).contains(&self.layers) {
            return Err((
                "terrain.layers",
                "must be within 4..=8: Mobile-Low's stand-ins are among the first 4",
            ));
        }
        Ok(())
    }

    /// The main pass's constants for the look: each of [`Self::noise`], [`Self::normal_maps`],
    /// [`Self::slope_side`], [`Self::broad`], [`Self::broad_slope`], [`Self::wet`] and [`Self::wet_open`], on or
    /// off.
    pub(crate) fn constants(&self) -> [(&'static str, f64); 7] {
        let on = |on: bool| f64::from(u8::from(on));
        [
            (override_constant::NOISE, on(self.noise)),
            (override_constant::NORMAL_MAPS, on(self.normal_maps)),
            (override_constant::SIDE, on(self.slope_side)),
            (override_constant::BROAD, on(self.broad)),
            (override_constant::BROAD_SLOPE, on(self.broad_slope)),
            (override_constant::WET, on(self.wet)),
            (override_constant::WET_OPEN, on(self.wet_open)),
        ]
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

    /// A bound of the grid, in metres, the drawn ground stands on at a metre of distance from the eye across the
    /// ground, at any spacing (M6 W16d: what an impostor tree's sink reads, `foliage_field::impostor_sink`). A point
    /// `d` metres off is drawn by a level-`L` node only if the node's nearest point lies past the next finer
    /// level's range, `range(L − 1) < d`, so `range(L) < 2d`; its vertices may morph toward level `L + 1`'s grid,
    /// twice `L`'s; and a level's grid is its range over `near × patch`. So the coarsest grid at `d` is under
    /// `4d / (near × patch)`, wherever `d` is at least half the finest level's range (an impostor is drawn past it).
    #[must_use]
    pub fn sink_grid(&self) -> f32 {
        4.0 / (self.near * self.patch as f32)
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
    /// Cell `[x, z]` counted from the first, if the terrain has it: `None` for one outside, however far (M6 W14b: a
    /// pushed cell is anyone's number, so this never overflows).
    #[must_use]
    pub fn cell_of(&self, [x, z]: [i32; 2]) -> Option<[u32; 2]> {
        let along = |at: i32, axis: usize| {
            at.checked_sub(self.first[axis])
                .and_then(|from| u32::try_from(from).ok())
                .filter(|&from| from < self.cells[axis])
        };
        Some([along(x, 0)?, along(z, 1)?])
    }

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
        let span = self.height_max - self.height_min;
        let samples_fit = self
            .cells
            .iter()
            .all(|cells| cells.checked_mul(steps as u32).and_then(|count| count.checked_add(1)).is_some());
        if !real
            || self.cells.contains(&0)
            || !span.is_finite()
            || span <= 0.0
            || !samples_fit
            || self.cells[0].checked_mul(self.cells[1]).is_none()
            || !self.corner().into_iter().chain(self.far()).all(f32::is_finite)
        {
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
    /// No layers, or more than the control map can name.
    #[error("the terrain has {0} layers, not 1 to 8")]
    Layers(usize),
    /// Its look doesn't fit its layers: the problem.
    #[error("the terrain's look {0}")]
    Look(String),
    /// More than the device's textures hold.
    #[error(
        "the device's textures can't hold the terrain's {slots} pages, its {coarse:?} coarse map or its {cells:?} cells"
    )]
    Device { slots: u32, coarse: [u32; 2], cells: [u32; 2] },
    /// The device can't hold a slot of its layers' textures as an array (M6 W13b).
    #[error(
        "the device can't hold the terrain's {slot} as an array: {layers} layers of {format:?}, {side} texels a side"
    )]
    LayerArray { slot: &'static str, format: sapphire_assets::texture::TextureFormat, side: u32, layers: u32 },
    /// An edit for a renderer that draws no terrain (M6 W14b).
    #[error("the renderer draws no terrain to edit")]
    None,
    /// An edit of a cell the terrain doesn't cover (M6 W14b).
    #[error("cell ({x}, {z}) isn't the terrain's")]
    Cell { x: i32, z: i32 },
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
    /// The main view's quarters' light lists on the per-object path (M6 W13d): the first's index in the list
    /// buffer and how many there are, a quarter each in draw order; none (`[0, 0]`) on a frame without them.
    pub lists: [u32; 2],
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
    /// Of the cascades' quarters, those a balanced refit's second half drew as its first half chose them, through its
    /// uniforms (M6 S1f); not in [`Self::cast_patches`].
    pub held_quarters: u32,
    /// Tiles resident as pages.
    pub pages_resident: u32,
    /// Pages uploaded this frame.
    pub pages_uploaded: u32,
    /// Tiles an edit took again since the frame before (M6 W14b, `Renderer::edit_terrain`): each its rectangle of the
    /// coarse map and its page, if resident, written alone.
    pub tiles_edited: u32,
    /// The quadtree's walks, the main view's and the cascades', in microseconds.
    pub quadtree_us: u32,
    /// On the per-object light path (M6 W13d): the main view's quarters whose light lists were chosen this frame
    /// (the rest kept theirs: the frame's lights and the quarter unchanged), and those whose list holds a light.
    pub light_lists: u32,
    pub patches_lit: u32,
    /// What it holds on the GPU (the page array, the coarse map, the page table, the layers' two arrays, the
    /// instance, index and uniform buffers) and on the CPU (every tile's heights, control words and tints, and
    /// the layers' textures, [`TerrainTiles`]), in bytes: the memory ledger's terrain rows. The textures are a
    /// zone's cooked layer table's bytes, shared with the asset server, which counts them again in its pool.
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
