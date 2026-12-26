//! Terrain in a frame (see the [module docs](super#drawing)): a zone's tiles as the GPU reads them, and each
//! frame's patches as instances of one quarter-patch mesh.
//!
//! [`TerrainFrame`] is the CPU half: the tiles, the quadtree and the pages, and each frame's selection as
//! [`QuarterInstance`]s, a quarter of a patch each, with the frame's [`TerrainStats`]. [`TerrainGpu`] is the
//! GPU half: group 2 of every terrain pipeline (`terrain_fetch.wgsl`'s bindings 2 to 5: the uniforms, the page
//! array, the coarse map and the page table), the instance buffer and the quarter's index buffer, which it
//! fills from a [`TerrainFrame`] and draws with whichever pipeline the pass binds.

use std::num::NonZeroU64;
use std::ops::Range;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use sapphire_assets::material::TerrainParams;
use sapphire_assets::texture::TextureDesc;
use sapphire_math::Frustum;
use sapphire_rhi::wgpu;

use crate::counts::PassCounts;
use crate::shadows::BalancedHalves;
use crate::shadows::MAX_CASCADES;
use crate::shadows::region::CasterRegions;

use super::{
    GpuTerrain, PAGE_RETURN, Pages, Quadtree, Selection, TerrainError, TerrainSettings, TerrainShape,
    TerrainStats,
};

/// Per cascade, the eye a replayed cascade chooses and morphs its quarters from (M6 S1g; [`TerrainFrame::replay`]).
pub(crate) type ReplayEyes = [Option<[f32; 3]>; MAX_CASCADES];

/// The most layers a terrain has: the control map's three bits name one of eight.
pub const MAX_LAYERS: usize = 8;

/// A square's two triangles, as `[i, j]` offsets from its −X −Z sample: cut on its −X −Z to +X +Z diagonal,
/// counter-clockwise seen from above, as `sapphire_zone::terrain::SQUARE_TRIANGLES` cuts the collision world's
/// and the navmesh's (a test holds the two equal).
pub const SQUARE_TRIANGLES: [[[u32; 2]; 3]; 2] = [[[0, 0], [0, 1], [1, 1]], [[0, 0], [1, 1], [1, 0]]];

/// One cell's tile as the renderer draws it: its heights, its control map and its tint, `side × side` each, row
/// after row along +Z (`sapphire_zone::terrain::TileFile`'s channels of the same names).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TerrainTile {
    pub heights: Vec<u16>,
    pub control: Vec<u32>,
    /// sRGB, the fourth byte spare.
    pub tint: Vec<[u8; 4]>,
}

/// A zone's terrain, for [`Renderer::set_terrain`](crate::Renderer::set_terrain): where it lies, every cell's
/// tile and its look.
#[derive(Clone, Debug, PartialEq)]
pub struct TerrainTiles {
    pub shape: TerrainShape,
    /// Each cell's tile, row after row along +Z from [`TerrainShape::first`]: `cells[0] × cells[1]` of them.
    pub tiles: Vec<TerrainTile>,
    pub look: TerrainLook,
}

/// A terrain's look (M6 W13b, the [module docs](super#the-look-m6-w13b)): its layer table's textures, tiling and
/// Mobile-Low stand-ins, a layer each in the table's order, 1 to [`MAX_LAYERS`] of them, and its material's block.
#[derive(Clone, Debug, PartialEq)]
pub struct TerrainLook {
    /// Metres one repeat of each layer's textures reaches.
    pub tiling: Vec<f32>,
    /// The layer each draws as on a tier that holds fewer than the table: itself among the first
    /// [`LOW_LAYERS`](super::LOW_LAYERS), one of those past them.
    pub low: Vec<u8>,
    /// What each layer's stand-in's colour is multiplied by where a tier draws the layer through it, linear RGB:
    /// the layer's mean albedo over the stand-in's (line 47's review); white for a layer the tier holds.
    pub low_color: Vec<[f32; 3]>,
    /// Each layer's albedo's mean colour, linear RGB, each channel 0 to 1 (M6 G4d): what the grass ring's edge takes
    /// of its ground on the CPU ([`TerrainFrame::ground_color`]); white for a layer whose table names none.
    pub mean: Vec<[f32; 3]>,
    pub albedo: LayerTextures,
    pub normal: LayerTextures,
    /// The terrain material's GPU block (`sapphire_assets::material::TerrainMaterial::gpu_params`).
    pub params: TerrainParams,
}

impl TerrainLook {
    /// A look of plain layers, for tests and tools: each layer's albedo a single sRGB texel of `colors`' colour,
    /// its normal map flat, tiling every 4 m, past the fourth standing in as the first, with the terrain
    /// material's defaults.
    #[must_use]
    pub fn plain(colors: &[[u8; 3]]) -> Self {
        use sapphire_assets::texture::{Swizzle, TextureFormat};
        let texel = |format| TextureDesc {
            format,
            width: 1,
            height: 1,
            mip_level_count: 1,
            swizzle: Swizzle::IDENTITY,
        };
        Self {
            tiling: vec![4.0; colors.len()],
            low: (0..colors.len())
                .map(|layer| if layer < super::LOW_LAYERS { layer as u8 } else { 0 })
                .collect(),
            low_color: vec![[1.0; 3]; colors.len()],
            mean: colors
                .iter()
                .map(|color| color.map(|code| sapphire_math::color::srgb_to_linear(f32::from(code) / 255.0)))
                .collect(),
            albedo: LayerTextures::from_layers(
                texel(TextureFormat::Rgba8UnormSrgb),
                colors.iter().map(|&[r, g, b]| vec![r, g, b, 255]).collect(),
            ),
            normal: LayerTextures::from_layers(
                texel(TextureFormat::Rg8Unorm),
                vec![vec![128, 128]; colors.len()],
            ),
            params: sapphire_assets::material::TerrainMaterial::default().gpu_params(),
        }
    }
}

/// One slot's textures of a layer table, every layer's of one shape (the cook holds them so): copied whole into
/// one array. The bytes are shared, not copied: a zone's are its cooked table's, which the asset server keeps for
/// as long as the zone holds it, so the renderer keeps them for a tier change (a Mobile-Low renderer's arrays hold
/// four layers, and the next tier's may want eight) with no copy of its own.
#[derive(Clone)]
pub struct LayerTextures {
    pub desc: TextureDesc,
    /// What the layers lie in.
    pub bytes: Arc<dyn AsRef<[u8]> + Send + Sync>,
    /// Each layer's levels in [`Self::bytes`], largest first, each tightly packed as a cooked texture's, one
    /// after another.
    pub layers: Vec<Range<usize>>,
}

impl std::fmt::Debug for LayerTextures {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LayerTextures").field("desc", &self.desc).field("layers", &self.layers).finish()
    }
}

impl PartialEq for LayerTextures {
    fn eq(&self, other: &Self) -> bool {
        self.desc == other.desc
            && self.layers.len() == other.layers.len()
            && (0..self.layers.len()).all(|layer| self.layer(layer) == other.layer(layer))
    }
}

impl LayerTextures {
    /// Layers of their own bytes, each its levels one after another, for tests and tools.
    #[must_use]
    pub fn from_layers(desc: TextureDesc, layers: Vec<Vec<u8>>) -> Self {
        let mut ranges = Vec::with_capacity(layers.len());
        for layer in &layers {
            let start = ranges.last().map_or(0, |range: &Range<usize>| range.end);
            ranges.push(start..start + layer.len());
        }
        Self { desc, bytes: Arc::new(layers.concat()), layers: ranges }
    }

    /// Layer `layer`'s levels, empty where its range lies outside the bytes (which a terrain's validation refuses).
    #[must_use]
    pub fn layer(&self, layer: usize) -> &[u8] {
        let bytes = (*self.bytes).as_ref();
        self.layers.get(layer).and_then(|range| bytes.get(range.clone())).unwrap_or_default()
    }

    /// Its bytes, every layer's every level.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.layers.iter().map(|layer| layer.len() as u64).sum()
    }

    /// Checks each layer holds every level of its shape.
    fn validate(&self, slot: &str, count: usize) -> Result<(), TerrainError> {
        let problem = |problem: String| Err(TerrainError::Look(format!("{slot}: {problem}")));
        if let Err(error) = self.desc.validate() {
            return problem(error.to_string());
        }
        if self.layers.len() != count {
            return problem(format!("{} textures for {count} layers", self.layers.len()));
        }
        let expected: u64 = (0..self.desc.mip_level_count).map(|level| self.desc.level_byte_len(level)).sum();
        let within = (*self.bytes).as_ref().len();
        let wrong = |layer: &Range<usize>| layer.len() as u64 != expected || layer.end > within;
        if let Some(index) = self.layers.iter().position(wrong) {
            return problem(format!("layer {index}'s levels aren't the {expected} bytes of its shape"));
        }
        Ok(())
    }
}

impl TerrainTiles {
    /// The tile of the cell `cell` cells from the first.
    #[must_use]
    pub fn tile(&self, cell: [u32; 2]) -> &TerrainTile {
        &self.tiles[(cell[1] * self.shape.cells[0] + cell[0]) as usize]
    }

    /// Checks every tile is its side's and the layers fit.
    fn validate(&self) -> Result<(), TerrainError> {
        self.shape.validate()?;
        let [across, along] = self.shape.cells;
        let expected = (self.shape.side() * self.shape.side()) as usize;
        if self.tiles.len() != (across * along) as usize {
            return Err(TerrainError::Tiles { found: self.tiles.len(), expected: (across * along) as usize });
        }
        for (index, tile) in self.tiles.iter().enumerate() {
            let found = tile.heights.len().max(tile.control.len());
            if tile.heights.len() != expected || tile.control.len() != expected {
                let cell = [index as u32 % across, index as u32 / across];
                let [x, z] = [0, 1].map(|axis| self.shape.first[axis] + cell[axis] as i32);
                return Err(TerrainError::Tile { x, z, found, expected });
            }
        }
        let look = &self.look;
        let count = look.tiling.len();
        if count == 0 || count > MAX_LAYERS {
            return Err(TerrainError::Layers(count));
        }
        for (index, tile) in self.tiles.iter().enumerate() {
            if tile.tint.len() != expected {
                let cell = [index as u32 % across, index as u32 / across];
                let [x, z] = [0, 1].map(|axis| self.shape.first[axis] + cell[axis] as i32);
                return Err(TerrainError::Tile { x, z, found: tile.tint.len(), expected });
            }
        }
        let problem = |problem: String| Err(TerrainError::Look(problem));
        if look.low.len() != count {
            return problem(format!("has {} stand-ins for {count} layers", look.low.len()));
        }
        if let Some(index) = (0..count).find(|&index| {
            let low = usize::from(look.low[index]);
            if index < super::LOW_LAYERS { low != index } else { low >= super::LOW_LAYERS }
        }) {
            return problem(format!("has layer {index} stand in as {}", look.low[index]));
        }
        if look.low_color.len() != count
            || look.low_color.iter().flatten().any(|channel| !(channel.is_finite() && *channel > 0.0))
        {
            return problem(format!("has stand-in colours {:?} for {count} layers", look.low_color));
        }
        if look.mean.len() != count
            || look.mean.iter().flatten().any(|channel| !(0.0..=1.0).contains(channel))
        {
            return problem(format!("has mean colours {:?} for {count} layers", look.mean));
        }
        if look.tiling.iter().any(|tiling| !(tiling.is_finite() && *tiling > 0.0)) {
            return problem(format!("tiles its layers every {:?} m", look.tiling));
        }
        let slope = look.params.modes[2];
        if slope as usize > count {
            return problem(format!("lays layer {} over slopes, past its {count}", slope - 1));
        }
        look.albedo.validate("albedo", count)?;
        look.normal.validate("normal", count)
    }
}

/// What group 2 of every terrain pipeline holds in its uniforms (WGSL `TerrainDraw` in
/// `shaders/terrain_fetch.wgsl`, 624 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuTerrainDraw {
    pub terrain: GpuTerrain,
    /// Squares a quarter has a side, the first level the coarse map serves, a tile's samples a side, cells
    /// along X.
    pub sizes: [u32; 4],
    /// Cells along Z, the table's layers, the layers the arrays hold, the arrays' swizzles (the albedo's code in
    /// the low 12 bits, the normal map's above, as a material packs two slots).
    pub cells: [u32; 4],
    /// Each layer's slot in the arrays: its own, or its stand-in where the tier holds fewer.
    pub slots: [u32; MAX_LAYERS],
    /// One over each layer's tiling in metres.
    pub tiling: [f32; MAX_LAYERS],
    pub look: TerrainParams,
    /// What each layer's slot's colour is multiplied by where the tier draws the layer through its stand-in
    /// ([`TerrainLook::low_color`]), in RGB, and 0; white for a layer it holds (line 47's review).
    pub stand_in: [[f32; 4]; MAX_LAYERS],
}

/// One instanced draw of the quarter mesh: its node's −X −Z sample, its level and which quarter (`x + 2 z`).
pub(crate) type QuarterInstance = [u32; 4];

/// The CPU half of terrain's drawing (see the [module docs](crate::terrain)).
#[derive(Clone, Debug)]
pub struct TerrainFrame {
    tiles: TerrainTiles,
    tree: Quadtree,
    pages: Pages,
    selection: Selection,
    /// A shadow cascade's patches, each in turn ([`Self::prepare_casts`]).
    cast: Selection,
    /// The main view's quarters, then each cascade's, each view's with no hole first and those over one after.
    instances: Vec<QuarterInstance>,
    /// The main view's quarters among [`Self::instances`], with no hole and over one ([`Split`]).
    main: Split,
    /// Each cascade that casts terrain this frame, by its index, and its quarters among [`Self::instances`].
    casts: Vec<(usize, Split)>,
    /// Each tile's holes' bounds, in squares from the terrain's first sample, `[x0, z0, x1, z1)`: the tiles with
    /// a hole only, gathered from [`Self::tile_holes`].
    holes: Vec<[u32; 4]>,
    /// Each tile's holes' bounds, or `None`, a tile a cell in [`TerrainTiles::tiles`]' order: what an edit of one
    /// tile works out again (M6 W14b).
    tile_holes: Vec<Option<[u32; 4]>>,
    /// Tiles taken again by edits since the last [`Self::prepare`] ([`TerrainStats::tiles_edited`]).
    edited: u32,
    /// Tiles taken again by edits over its life (M6 S1f): what a balanced refit's second half's patches stand on.
    edits: u64,
    /// The halves of a balanced refit the frame draws (M6 S1f), which [`Self::prepare_casts`] splits a first half's
    /// quarters by and draws a second half's kept ones for.
    pub(crate) halves: BalancedHalves,
    /// A balanced refit's second half's share of its quarters, as its first half chose them (M6 S1f), and the one a
    /// second half draws from, set aside at its frame's start so a first half then keeps its own in the other.
    kept: KeptQuarters,
    kept_drawn: KeptQuarters,
    /// The cascade whose quarters this frame are a balanced refit's second half (M6 S1f), drawn through the group
    /// that binds its first half's uniforms.
    held_cast: Option<usize>,
    /// This frame's first half kept quarters for its second (M6 S1f), whose uniforms are the frame's.
    kept_now: bool,
    /// Per cascade drawn again only because the receivers in view left the region its map was culled to (M6 S1g,
    /// the shadow plan's): the eye its map's patches were chosen from, which this frame's are chosen and morph from
    /// ([`TerrainDraw::draw_cast`] through uniforms of that eye), so they draw as that map holds them.
    replays: ReplayEyes,
    /// A view's quarters over a hole while its list is made (kept, so a frame allocates nothing).
    holed: Vec<QuarterInstance>,
    eye: [f32; 3],
    pub(super) stats: TerrainStats,
    /// The main view's quarters' light lists on the per-object path (M6 W13d, [`Self::choose_lights`]).
    pub(super) lights: super::lights::QuarterLights,
    /// Every tile's heights, control words and tints and the layers' textures, in bytes
    /// ([`TerrainStats::cpu_bytes`]): the textures a zone's cooked table's, shared ([`LayerTextures`]).
    cpu_bytes: u64,
    /// The layers the arrays hold: the table's, at most the tier's.
    held: u32,
}

impl TerrainFrame {
    /// The quadtree and pages over `tiles` on `settings`: refused when a tile isn't its side's, the layers don't
    /// fit, or the tier's pages can't hold what an eye can reach.
    pub fn new(tiles: TerrainTiles, settings: TerrainSettings) -> Result<Self, TerrainError> {
        tiles.validate()?;
        let tree = Quadtree::new(tiles.shape, settings, |cell| tiles.tile(cell).heights.as_slice())?;
        let pages = Pages::new(tiles.shape, &settings)?;
        let channels = |tile: &TerrainTile| {
            size_of_val(tile.heights.as_slice())
                + size_of_val(tile.control.as_slice())
                + size_of_val(tile.tint.as_slice())
        };
        let cpu_bytes = tiles.tiles.iter().map(|tile| channels(tile) as u64).sum::<u64>()
            + tiles.look.albedo.bytes()
            + tiles.look.normal.bytes();
        let held = (tiles.look.tiling.len() as u32).min(settings.layers);
        let tile_holes: Vec<_> = (0..tiles.tiles.len()).map(|index| hole_bounds(&tiles, index)).collect();
        let holes = tile_holes.iter().flatten().copied().collect();
        Ok(Self {
            cpu_bytes,
            held,
            holes,
            tile_holes,
            edited: 0,
            edits: 0,
            halves: BalancedHalves::default(),
            kept: KeptQuarters::default(),
            kept_drawn: KeptQuarters::default(),
            held_cast: None,
            kept_now: false,
            replays: [None; MAX_CASCADES],
            holed: Vec::new(),
            tiles,
            tree,
            pages,
            selection: Selection::default(),
            cast: Selection::default(),
            instances: Vec::new(),
            main: Split::default(),
            casts: Vec::new(),
            eye: [0.0; 3],
            stats: TerrainStats::default(),
            lights: Default::default(),
        })
    }

    #[must_use]
    pub fn tree(&self) -> &Quadtree {
        &self.tree
    }

    #[must_use]
    pub fn shape(&self) -> &TerrainShape {
        &self.tiles.shape
    }

    /// The tiles it was laid out over: what another tier lays out again ([`Renderer::take_tier`]).
    ///
    /// [`Renderer::take_tier`]: crate::Renderer::take_tier
    #[must_use]
    pub fn tiles(&self) -> &TerrainTiles {
        &self.tiles
    }

    /// Squares a quarter of a patch has a side.
    #[must_use]
    pub fn quarter_squares(&self) -> u32 {
        self.tree.settings().patch / 2
    }

    /// The quarter mesh's indices for `squares` squares a side: its vertices numbered row after row along +Z,
    /// `squares + 1` a row, each square cut into [`SQUARE_TRIANGLES`].
    #[must_use]
    pub fn quarter_indices(squares: u32) -> Vec<u32> {
        let row = squares + 1;
        let vertex = |[i, j]: [u32; 2]| j * row + i;
        let mut indices = Vec::with_capacity((squares * squares * 6) as usize);
        for j in 0..squares {
            for i in 0..squares {
                for triangle in SQUARE_TRIANGLES {
                    indices.extend(triangle.map(|[di, dj]| vertex([i + di, j + dj])));
                }
            }
        }
        indices
    }

    /// The quarter mesh's edges for `squares` squares a side, as line lists (M6 W13c, the wireframe debug view's):
    /// each of [`Self::quarter_indices`]' triangles' three edges, two indices each, an edge two triangles share
    /// twice.
    #[must_use]
    pub fn quarter_edges(squares: u32) -> Vec<u32> {
        let triangles = Self::quarter_indices(squares);
        triangles.as_chunks::<3>().0.iter().flat_map(|&[a, b, c]| [a, b, b, c, c, a]).collect()
    }

    /// The coarse map's size, `[x, z]`: every `2^coarse_level`th sample and the last.
    #[must_use]
    pub fn coarse_size(&self) -> [u32; 2] {
        let step = 1u32 << self.tree.settings().coarse_level;
        self.tiles.shape.samples().map(|samples| (samples - 1).div_ceil(step) + 1)
    }

    /// The sample `[i, j]`'s texel ([`texel`]).
    fn texel(&self, sample: [u32; 2]) -> Texel {
        let (cell, local) = self.tiles.shape.locate(sample);
        texel(self.tiles.tile(cell), (local[1] * self.tiles.shape.side() + local[0]) as usize)
    }

    /// The layers the arrays hold: the table's, at most the tier's [`TerrainSettings::layers`].
    #[must_use]
    pub fn held_layers(&self) -> u32 {
        self.held
    }

    /// Each layer's slot in the arrays: itself where the arrays hold it (the first [`Self::held_layers`]), else
    /// its stand-in, one of the first [`LOW_LAYERS`](super::LOW_LAYERS), which every tier holds.
    #[must_use]
    pub fn slots(&self) -> [u32; MAX_LAYERS] {
        let look = &self.tiles.look;
        std::array::from_fn(|layer| match look.low.get(layer) {
            Some(&low) if layer as u32 >= self.held => u32::from(low),
            _ => layer as u32,
        })
    }

    /// What each layer's slot's colour is multiplied by: its [`TerrainLook::low_color`] where the tier draws it
    /// through its stand-in (past [`Self::held_layers`]), else white.
    #[must_use]
    pub fn stand_in_colors(&self) -> [[f32; 4]; MAX_LAYERS] {
        let look = &self.tiles.look;
        std::array::from_fn(|layer| match look.low_color.get(layer) {
            Some(&[r, g, b]) if layer as u32 >= self.held => [r, g, b, 0.0],
            _ => [1.0, 1.0, 1.0, 0.0],
        })
    }

    /// The look the tiles were given with.
    #[must_use]
    pub fn look(&self) -> &TerrainLook {
        &self.tiles.look
    }

    /// The ground's colour over the box `[min, max]` across it (`[x, z]` in metres, M6 G4d): the mean, in linear
    /// RGB, of the coarse map's texels nearest some point of the box (the texels a blade rooted in it would read, at
    /// least one), each its base and overlay layers' colours by its blend, under its tint. A layer's colour is its
    /// slot's albedo mean ([`TerrainLook::mean`]) times the look's colour of the slot, times the layer's stand-in
    /// colour where the tier draws it through one ([`Self::slots`], [`Self::stand_in_colors`]), as terrain draws a
    /// layer from afar: terrain's albedo at a glance, without its textures' detail, its blend's heights or the slope
    /// rule. What the grass ring's edge takes a chunk at a time.
    #[must_use]
    pub fn ground_color(&self, min: [f32; 2], max: [f32; 2]) -> [f32; 3] {
        let shape = &self.tiles.shape;
        let look = &self.tiles.look;
        let corner = shape.corner();
        let step = (1u32 << self.tree.settings().coarse_level) as f32;
        let last = shape.samples().map(|samples| (samples - 1) as f32);
        let size = self.coarse_size();
        // The texel a point reads: its sample held to the terrain, then the nearest coarse one.
        let at = |axis: usize, metres: f32| {
            let local = ((metres - corner[axis]) / shape.spacing).clamp(0.0, last[axis]);
            ((local / step).round() as u32).min(size[axis] - 1)
        };
        let (slots, stand_in) = (self.slots(), self.stand_in_colors());
        let count = look.tiling.len().max(1);
        let layer = |layer: u32| {
            let held = (layer as usize).min(count - 1);
            let slot = slots[held] as usize;
            let (mean, color) = (look.mean[slot], look.params.layers[slot]);
            std::array::from_fn::<f32, 3, _>(|c| mean[c] * color[c] * stand_in[held][c])
        };
        let mut sum = [0.0f32; 3];
        let (first, end) = ([at(0, min[0]), at(1, min[1])], [at(0, max[0]), at(1, max[1])]);
        for k in first[1]..=end[1] {
            for i in first[0]..=end[0] {
                let sample =
                    [((i as f32) * step).min(last[0]) as u32, ((k as f32) * step).min(last[1]) as u32];
                let [_, control, red_green, blue] = self.texel(sample);
                let blend = f32::from((control >> 8) as u8) / 255.0;
                let (base, overlay) = (layer(u32::from(control & 7)), layer(u32::from((control >> 4) & 7)));
                let [red, green] = red_green.to_le_bytes();
                let tint = [red, green, blue.to_le_bytes()[0]];
                for c in 0..3 {
                    let ground = base[c] + (overlay[c] - base[c]) * blend;
                    sum[c] += ground * sapphire_math::color::srgb_to_linear(f32::from(tint[c]) / 255.0);
                }
            }
        }
        let texels = ((end[0] - first[0] + 1) * (end[1] - first[1] + 1)) as f32;
        sum.map(|total| total / texels)
    }

    /// The coarse map's texels, row after row along +Z: texel `k` holds sample `k × 2^coarse_level`, the last
    /// the terrain's last sample. Its hole bit is its square's: set only where every square of the field under
    /// the coarse square it starts is a hole, each read from the tile that owns it (a sample on a cell's edge is
    /// its −X −Z tile's, whose edge sample keys no square). So where a tile's page isn't resident, ground drawn
    /// from the coarse map misses a hole smaller than its square and never cuts one larger than the field's.
    #[must_use]
    pub fn coarse_texels(&self) -> Vec<Texel> {
        self.coarse_texels_in([0, 0], self.coarse_size())
    }

    /// The coarse map's texels from texel `origin`, `size` of them along X and Z, row after row along +Z
    /// ([`Self::coarse_texels`]' of them).
    #[must_use]
    pub fn coarse_texels_in(&self, origin: [u32; 2], size: [u32; 2]) -> Vec<Texel> {
        let step = 1u32 << self.tree.settings().coarse_level;
        let last = self.tiles.shape.samples().map(|samples| samples - 1);
        let hole = u16::from_le_bytes([0, (HOLE_BIT >> 16) as u8]);
        (origin[1]..origin[1] + size[1])
            .flat_map(|k| (origin[0]..origin[0] + size[0]).map(move |i| [i, k]))
            .map(|[i, k]| {
                let sample = [(i * step).min(last[0]), (k * step).min(last[1])];
                let mut texel = self.texel(sample);
                texel[3] &= !hole;
                let end = [0, 1].map(|axis| (sample[axis] + step).min(last[axis]));
                if self.all_holes(sample, end) {
                    texel[3] |= hole;
                }
                texel
            })
            .collect()
    }

    /// The coarse map's texels a tile's samples reach, as an origin and a size in texels: each texel whose sample is
    /// one of the tile's, or whose square (its hole bit) meets one of the tile's squares. Every other texel reads
    /// nothing of the tile, so an edit of it writes these alone (M6 W14b).
    #[must_use]
    pub fn coarse_rect(&self, cell: [u32; 2]) -> ([u32; 2], [u32; 2]) {
        let step = 1u32 << self.tree.settings().coarse_level;
        let squares = self.tiles.shape.side() - 1;
        let last = self.tiles.shape.samples().map(|samples| samples - 1);
        let size = self.coarse_size();
        let span = [0, 1].map(|axis| {
            let (from, to) = (cell[axis] * squares, (cell[axis] + 1) * squares);
            // The last texel stands on the last sample, wherever the step falls.
            let end = if to >= last[axis] { size[axis] - 1 } else { to / step };
            (from / step, end)
        });
        let origin = span.map(|(from, _)| from);
        (origin, [0, 1].map(|axis| span[axis].1 - span[axis].0 + 1))
    }

    /// Takes new versions of tiles (M6 W14b), each the cell's `cell` cells from the first: the quadtree's spans
    /// over them and their holes' bounds worked out again, the rest as they were. Refused whole, changing nothing,
    /// for a cell outside the terrain or a tile not its side's. Returns the cells, for their uploads.
    pub fn replace_tiles(
        &mut self,
        tiles: Vec<([u32; 2], TerrainTile)>,
    ) -> Result<Vec<[u32; 2]>, TerrainError> {
        let shape = self.tiles.shape;
        let expected = (shape.side() * shape.side()) as usize;
        for (cell, tile) in &tiles {
            let [x, z] = [0, 1].map(|axis| shape.first[axis] + cell[axis] as i32);
            if cell[0] >= shape.cells[0] || cell[1] >= shape.cells[1] {
                return Err(TerrainError::Cell { x, z });
            }
            let lengths = [tile.heights.len(), tile.control.len(), tile.tint.len()];
            if let Some(&found) = lengths.iter().find(|&&length| length != expected) {
                return Err(TerrainError::Tile { x, z, found, expected });
            }
        }
        let squares = shape.side() - 1;
        let mut cells = Vec::with_capacity(tiles.len());
        for (cell, tile) in tiles {
            let index = (cell[1] * shape.cells[0] + cell[0]) as usize;
            self.tiles.tiles[index] = tile;
            let all = &self.tiles;
            let (from, to) = (cell.map(|at| at * squares), cell.map(|at| (at + 1) * squares));
            self.tree.refresh(from, to, |cell| all.tile(cell).heights.as_slice());
            self.tile_holes[index] = hole_bounds(&self.tiles, index);
            if !cells.contains(&cell) {
                cells.push(cell);
            }
        }
        self.holes = self.tile_holes.iter().flatten().copied().collect();
        self.edited += cells.len() as u32;
        self.edits += cells.len() as u64;
        // The heights a quarter spans, which its light list was chosen over (M6 W13d), may have moved.
        self.lights.forget();
        Ok(cells)
    }

    /// Contact height for the trail, from the current tiles even before their pages
    /// are resident. Match the diagonal and hole ownership of the zone's height query.
    pub(crate) fn ground_at(&self, x: f32, z: f32) -> Option<f32> {
        let shape = self.shape();
        let cell = [x, z].map(|at| (at / shape.cell_size).floor());
        if !cell.iter().all(|&c| c >= i32::MIN as f32 && c < i32::MAX as f32) {
            return None;
        }
        let tile = self.tiles.tile(shape.cell_of(cell.map(|c| c as i32))?);
        let side = shape.side();
        let local = |at: f32, cell: f32| {
            let t = ((at - cell * shape.cell_size) / shape.spacing).clamp(0.0, (side - 1) as f32);
            let i = (t as u32).min(side - 2);
            (i, t - i as f32)
        };
        let (i, u) = local(x, cell[0]);
        let (j, v) = local(z, cell[1]);
        let start = j * side + i;
        if tile.control[start as usize] & HOLE_BIT != 0 {
            return None;
        }
        let height = |offset| self.tree.metres(tile.heights[(start + offset) as usize]);
        let (h00, h11) = (height(0), height(side + 1));
        let (s, t, middle) = if v >= u { (v, u, height(side)) } else { (u, v, height(1)) };
        Some(h00 + s * (middle - h00) + t * (h11 - middle))
    }

    /// The slot holding the cell `cell` cells from the first as a page, if one does.
    #[must_use]
    pub fn page_of(&self, cell: [u32; 2]) -> Option<u32> {
        let slot = self.pages.table()[(cell[1] * self.tiles.shape.cells[0] + cell[0]) as usize];
        (slot != super::NO_PAGE).then_some(slot)
    }

    /// Whether every square from sample `from` up to, not including, sample `to` is a hole in the field (none
    /// is when the range is empty), each read from the tile that owns it.
    fn all_holes(&self, from: [u32; 2], to: [u32; 2]) -> bool {
        let shape = &self.tiles.shape;
        let squares = shape.side() - 1;
        let owner = |at: u32, cells: u32| (at / squares).min(cells - 1);
        let square = |x: u32, z: u32| {
            let cell = [owner(x, shape.cells[0]), owner(z, shape.cells[1])];
            let local = [x - cell[0] * squares, z - cell[1] * squares];
            self.tiles.tile(cell).control[(local[1] * shape.side() + local[0]) as usize] & HOLE_BIT != 0
        };
        from[0] < to[0] && from[1] < to[1] && (from[1]..to[1]).all(|z| (from[0]..to[0]).all(|x| square(x, z)))
    }

    /// The page of the cell `cell` cells from the first into `texels`, cleared first: its tile's texels, row after
    /// row along +Z.
    pub fn page_texels_into(&self, cell: [u32; 2], texels: &mut Vec<Texel>) {
        let tile = self.tiles.tile(cell);
        texels.clear();
        texels.extend((0..tile.heights.len()).map(|index| texel(tile, index)));
    }

    /// The page slots, which the page array holds.
    #[must_use]
    pub fn page_slots(&self) -> u32 {
        self.pages.slots()
    }

    /// Each cell's slot, row after row along +Z, or [`NO_PAGE`](super::NO_PAGE).
    #[must_use]
    pub fn table(&self) -> &[u32] {
        self.pages.table()
    }

    /// A frame's CPU half for a view at `eye` (world `[x, y, z]`) within `frustum`: the tiles it reaches made
    /// resident (returned, each slot and the cell it now holds, for the caller to upload before the frame
    /// draws), its patches chosen and laid out as quarters, and the frame's counters.
    pub fn prepare(&mut self, eye: [f32; 3], frustum: Option<&Frustum>) -> Vec<(u32, [u32; 2])> {
        let stopwatch = sapphire_time::Stopwatch::start();
        self.eye = eye;
        (self.held_cast, self.kept_now, self.replays) = (None, false, [None; MAX_CASCADES]);
        let uploads = self.pages.follow([eye[0], eye[2]]).to_vec();
        self.tree.select(eye, frustum, 0, &mut self.selection);
        self.instances.clear();
        self.casts.clear();
        let squares = self.quarter_squares();
        self.main = quarters(&self.selection, squares, &self.holes, &mut self.instances, &mut self.holed);
        self.stats = TerrainStats {
            patches: self.selection.by_level(),
            cast_patches: 0,
            held_quarters: 0,
            pages_resident: self.pages.resident(),
            pages_uploaded: uploads.len() as u32,
            tiles_edited: std::mem::take(&mut self.edited),
            quadtree_us: stopwatch.elapsed().as_micros().min(u128::from(u32::MAX)) as u32,
            light_lists: 0,
            patches_lit: 0,
            gpu_bytes: 0,
            cpu_bytes: self.cpu_bytes,
        };
        uploads
    }

    /// Each of `cascades`' patches after [`Self::prepare`], from the same eye (so their levels morph as the main
    /// view's do, and meet without a crack): cascade `index` within its `frustum`, at no level finer than
    /// `finest`, a coarse level for a far cascade, whose texels are wider than its squares
    /// ([`Self::finest_for`]). Their quarters follow the main view's; their patches count in
    /// [`TerrainStats::cast_patches`].
    ///
    /// A balanced refit (M6 S1f, the frame's `halves`): a first half's cascade casts the first of its quarters, those
    /// with no hole then those over one, half of them by count (each the same mesh), the one over half among them,
    /// and keeps the rest; its second half casts those kept, as chosen then, through its first half's uniforms
    /// (`TerrainDraw::draw_cast`), so they morph from the eye they were chosen from.
    ///
    /// A cascade culled to the receivers in view (M6 S1g, its test in `regions`) casts only the patches that meet them;
    /// one drawn again only because the receivers left the region its map was culled to chooses them from the eye its
    /// map's were (`replays`), and casts them through uniforms of that eye.
    pub(crate) fn prepare_casts(
        &mut self,
        cascades: &[(usize, Frustum, u32)],
        (regions, replays): (&CasterRegions<'_>, &ReplayEyes),
    ) {
        let stopwatch = sapphire_time::Stopwatch::start();
        let halves = self.halves;
        // A second half's share, set aside here so a first half this frame keeps its own.
        let kept = halves.second.and_then(|(index, serial)| {
            let live = std::mem::replace(&mut self.kept.live, false);
            (live && self.kept.serial == serial && self.kept.cascade == index).then_some(index)
        });
        if kept.is_some() {
            std::mem::swap(&mut self.kept, &mut self.kept_drawn);
        }
        let mut kept = kept;
        for (index, frustum, finest) in cascades {
            if kept.take_if(|at| *at == *index).is_some() {
                let first = self.instances.len() as u32;
                self.instances.extend_from_slice(&self.kept_drawn.plain);
                let holes = self.instances.len() as u32;
                self.instances.extend_from_slice(&self.kept_drawn.holes);
                let split = Split { plain: first..holes, holes: holes..self.instances.len() as u32 };
                self.stats.held_quarters = self.instances.len() as u32 - first;
                if !split.is_empty() {
                    self.casts.push((*index, split));
                }
                self.held_cast = Some(*index);
                continue;
            }
            let region = regions.get(*index).copied().flatten();
            let replay = replays.get(*index).copied().flatten();
            if let Some(slot) = self.replays.get_mut(*index) {
                *slot = replay;
            }
            self.tree.select_within(
                replay.unwrap_or(self.eye),
                Some(frustum),
                region,
                *finest,
                &mut self.cast,
            );
            let squares = self.quarter_squares();
            let mut split = quarters(&self.cast, squares, &self.holes, &mut self.instances, &mut self.holed);
            if let Some((_, _, serial)) = halves.first.filter(|&(at, ..)| at == *index) {
                let end = split.holes.end;
                let cut = end - (end - split.plain.start) / 2;
                let quarters = &self.instances[cut as usize..end as usize];
                let at = split.holes.start.saturating_sub(cut).min(quarters.len() as u32) as usize;
                let (plain, holes) = quarters.split_at(at);
                self.kept_now = !plain.is_empty() || !holes.is_empty();
                let share = &mut self.kept;
                (share.live, share.serial, share.cascade) = (true, serial, *index);
                share.plain.clear();
                share.plain.extend_from_slice(plain);
                share.holes.clear();
                share.holes.extend_from_slice(holes);
                self.instances.truncate(cut as usize);
                split = Split {
                    plain: split.plain.start..split.plain.end.min(cut),
                    holes: split.holes.start.min(cut)..cut,
                };
            }
            if !split.is_empty() {
                self.casts.push((*index, split));
            }
            self.stats.cast_patches += self.cast.by_level().iter().sum::<u32>();
        }
        let spent = stopwatch.elapsed().as_micros().min(u128::from(u32::MAX)) as u32;
        self.stats.quadtree_us = self.stats.quadtree_us.saturating_add(spent);
    }

    /// The finest level a cascade of `texel` metres a texel casts terrain at: the first whose squares are at
    /// least a texel wide, since a finer one only adds triangles the map can't tell apart.
    #[must_use]
    pub fn finest_for(&self, texel: f32) -> u32 {
        let spacing = self.tiles.shape.spacing;
        let mut level = 0;
        while level < self.tree.top() && spacing * ((1u32 << level) as f32) < texel {
            level += 1;
        }
        level
    }

    /// What a balanced refit's second half's patches stand on now (M6 S1f, the shadow plan's [`TerrainHold`]): the
    /// main view's eye `eye` (x and z), how far it may move before a page they read may leave, and the edits so far.
    ///
    /// [`TerrainHold`]: crate::shadows::TerrainHold
    pub(crate) fn hold(&self, eye: glam::Vec2) -> crate::shadows::TerrainHold {
        let reach = Pages::reach(&self.tiles.shape, self.tree.settings());
        crate::shadows::TerrainHold { eye, margin: reach * (PAGE_RETURN - 1.0), edits: self.edits }
    }

    /// The eye cascade `index` chose its quarters from this frame where it is replayed (M6 S1g), else `None`.
    pub(crate) fn replay(&self, index: usize) -> Option<[f32; 3]> {
        self.replays.get(index).copied().flatten()
    }

    /// The quarters cascade `index` casts this frame, if any.
    pub(crate) fn cast_range(&self, index: usize) -> Option<Split> {
        self.casts.iter().find(|(cast, _)| *cast == index).map(|(_, split)| split.clone())
    }

    /// The main view's quarters this frame.
    pub(crate) fn main_range(&self) -> Split {
        self.main.clone()
    }

    /// Whether any tile has a hole.
    #[must_use]
    pub fn has_holes(&self) -> bool {
        !self.holes.is_empty()
    }

    /// The last prepared frame's quarters.
    #[must_use]
    pub(crate) fn instances(&self) -> &[QuarterInstance] {
        &self.instances
    }

    /// The last prepared frame's patches.
    #[must_use]
    pub fn selection(&self) -> &Selection {
        &self.selection
    }

    /// The last prepared frame's counters.
    #[must_use]
    pub fn stats(&self) -> TerrainStats {
        self.stats
    }

    /// The uniforms for the last prepared frame's eye.
    #[must_use]
    pub(crate) fn uniforms(&self) -> GpuTerrainDraw {
        self.uniforms_at(self.eye)
    }

    /// [`Self::uniforms`], its patches morphing as seen from `eye` (M6 S1g: a replayed cascade's).
    pub(crate) fn uniforms_at(&self, eye: [f32; 3]) -> GpuTerrainDraw {
        let shape = &self.tiles.shape;
        let look = &self.tiles.look;
        let swizzle =
            |textures: &LayerTextures| sapphire_assets::material::swizzle_code(textures.desc.swizzle);
        let mut tiling = [1.0; MAX_LAYERS];
        for (slot, metres) in tiling.iter_mut().zip(&look.tiling) {
            *slot = 1.0 / metres;
        }
        GpuTerrainDraw {
            terrain: GpuTerrain { lists: self.lights.range(), ..self.tree.gpu([eye[0], eye[2]]) },
            sizes: [self.quarter_squares(), self.tree.settings().coarse_level, shape.side(), shape.cells[0]],
            cells: [
                shape.cells[1],
                look.tiling.len() as u32,
                self.held,
                swizzle(&look.albedo) | swizzle(&look.normal) << 12,
            ],
            slots: self.slots(),
            tiling,
            look: look.params,
            stand_in: self.stand_in_colors(),
        }
    }
}

/// A page's or the coarse map's texel ([`TEXEL_FORMAT`]): the height; the control map's low 16 bits (base layer,
/// overlay layer, blend); the tint's red and green bytes; its blue byte, and the control map's bits 16 to 23 above
/// it (the hole and no-navigation bits).
pub type Texel = [u16; 4];

/// Sample `index` of `tile` as a texel.
fn texel(tile: &TerrainTile, index: usize) -> Texel {
    let control = tile.control[index];
    let [r, g, b, _] = tile.tint[index];
    [
        tile.heights[index],
        control as u16,
        u16::from_le_bytes([r, g]),
        u16::from_le_bytes([b, (control >> 16) as u8]),
    ]
}

/// A balanced refit's second half's share of a cascade's quarters, kept by its first half (M6 S1f): the refit's serial
/// and cascade (the shadow plan's [`BalancedHalves`]), and its quarters with no hole and over one; refilled each
/// first half, so a refit allocates nothing once its lists have grown.
#[derive(Clone, Debug, Default)]
struct KeptQuarters {
    /// Whether it holds a first half's share its second half hasn't drawn.
    live: bool,
    serial: u64,
    cascade: usize,
    plain: Vec<QuarterInstance>,
    holes: Vec<QuarterInstance>,
}

/// A view's quarters among a frame's: those with no hole, then those over one (M6 W13b), which draw through
/// the pipelines' alpha-tested variant.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Split {
    pub plain: Range<u32>,
    pub holes: Range<u32>,
}

impl Split {
    fn is_empty(&self) -> bool {
        self.plain.is_empty() && self.holes.is_empty()
    }

    /// Each list with the variant it draws through: `0` plain, `1` alpha-tested.
    pub(crate) fn lists(&self) -> [(usize, Range<u32>); 2] {
        [(0, self.plain.clone()), (1, self.holes.clone())]
    }
}

/// Tile `index`'s holes' bounds, in squares from the terrain's first sample, `[x0, z0, x1, z1)`, if it has any: a
/// square is a hole where its −X −Z sample's control word has the hole bit (the field's rule).
fn hole_bounds(tiles: &TerrainTiles, index: usize) -> Option<[u32; 4]> {
    let side = tiles.shape.side();
    let squares = side - 1;
    let tile = &tiles.tiles[index];
    let cell = [index as u32 % tiles.shape.cells[0], index as u32 / tiles.shape.cells[0]];
    let mut found: Option<[u32; 4]> = None;
    for j in 0..squares {
        for i in 0..squares {
            if tile.control[(j * side + i) as usize] & HOLE_BIT == 0 {
                continue;
            }
            let [x, z] = [cell[0] * squares + i, cell[1] * squares + j];
            found = Some(match found {
                None => [x, z, x + 1, z + 1],
                Some([x0, z0, x1, z1]) => [x0.min(x), z0.min(z), x1.max(x + 1), z1.max(z + 1)],
            });
        }
    }
    found
}

/// The control word's hole bit (`sapphire_zone::terrain::Control::HOLE`).
pub(crate) const HOLE_BIT: u32 = 1 << 16;

/// `selection`'s patches as quarters, into `out`: a whole patch is its four, each `squares` squares a side at
/// level 0. Those whose ground meets a tile's `holes` bounds follow the rest (`holed` holds them meanwhile).
fn quarters(
    selection: &Selection,
    squares: u32,
    holes: &[[u32; 4]],
    out: &mut Vec<QuarterInstance>,
    holed: &mut Vec<QuarterInstance>,
) -> Split {
    let first = out.len() as u32;
    holed.clear();
    for patch in selection.patches() {
        let span = squares << patch.level;
        for quarter in 0..4 {
            if patch.quarters & (1 << quarter) == 0 {
                continue;
            }
            let instance = [patch.base[0], patch.base[1], u32::from(patch.level), quarter];
            let x = patch.base[0] + (quarter & 1) * span;
            let z = patch.base[1] + (quarter >> 1) * span;
            let over =
                holes.iter().any(|&[x0, z0, x1, z1]| x < x1 && x0 < x + span && z < z1 && z0 < z + span);
            if over { holed.push(instance) } else { out.push(instance) }
        }
    }
    let plain = first..out.len() as u32;
    out.extend_from_slice(holed);
    Split { plain: plain.clone(), holes: plain.end..out.len() as u32 }
}

/// Group 2's bindings in every terrain pipeline (`terrain_fetch.wgsl`).
const UNIFORMS_BINDING: u32 = 2;
const PAGES_BINDING: u32 = 3;
const COARSE_BINDING: u32 = 4;
const TABLE_BINDING: u32 = 5;
const ALBEDO_BINDING: u32 = 6;
const NORMAL_BINDING: u32 = 7;
const SAMPLER_BINDING: u32 = 8;

/// The texels the page array and the coarse map hold ([`Texel`]), 8 bytes each.
const TEXEL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Uint;

/// A [`Texel`]'s bytes.
const TEXEL_BYTES: u32 = 8;

/// How the layers' textures are filtered on a GPU: trilinear, at most this many samples across.
const ANISOTROPY: u16 = 8;

/// How anisotropic the layers' sampler is on a device of `device_type`: [`ANISOTROPY`] on a GPU, and trilinear
/// alone on a software rasterizer (lavapipe, WARP, a machine with no GPU driver), where each of a pixel's
/// anisotropic samples is up to [`ANISOTROPY`] trilinear ones whose compressed texels it decodes in software,
/// and lavapipe under MSAA shades every block it rasterizes, hidden or not: with it, the phone tiers' valley
/// took 16 s a frame on lavapipe, against 0.6 before W13b's look (line 39's CI, 2026-12-09). No GPU's look
/// moves.
pub(super) fn layer_anisotropy(device_type: wgpu::DeviceType) -> u16 {
    if device_type == wgpu::DeviceType::Cpu { 1 } else { ANISOTROPY }
}

/// The quarter instances' vertex buffer layout: `@location(0)`, four `u32`s an instance.
pub(crate) const INSTANCE_LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: size_of::<QuarterInstance>() as u64,
    step_mode: wgpu::VertexStepMode::Instance,
    attributes: &[wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Uint32x4,
        offset: 0,
        shader_location: 0,
    }],
};

/// The GPU half of terrain's drawing (see the [module docs](crate::terrain)).
#[derive(Debug)]
pub(crate) struct TerrainGpu {
    bind_group: wgpu::BindGroup,
    uniforms: wgpu::Buffer,
    /// A balanced refit's second half's (M6 S1f): its first half's uniforms, written on that frame, and group 2
    /// binding them in the uniforms' place; counted in [`Self::bytes`] once a refit has used them.
    held_group: wgpu::BindGroup,
    held_uniforms: wgpu::Buffer,
    held_used: bool,
    /// Per cascade (M6 S1g): the uniforms of the eye a replayed cascade's patches were chosen from
    /// ([`TerrainFrame::replays`]), written on its frame, and group 2 binding them; counted in [`Self::bytes`] once
    /// a cascade has replayed.
    replay: Vec<(wgpu::Buffer, wgpu::BindGroup)>,
    replay_used: bool,
    pages: wgpu::Texture,
    /// The coarse map, which an edited tile writes a rectangle of (M6 W14b).
    coarse: wgpu::Texture,
    table: wgpu::Texture,
    indices: wgpu::Buffer,
    index_count: u32,
    /// The quarter's edges as line lists, which the wireframe debug view draws (M6 W13c).
    edges: wgpu::Buffer,
    edge_count: u32,
    instances: wgpu::Buffer,
    /// The main view's quarters, the first of the buffer's.
    /// The main view's quarters in [`Self::instances`].
    main: Split,
    /// A page's texels on their way to the page array, kept so an upload allocates once.
    texels: Vec<Texel>,
    /// Its textures', uniforms' and indices' bytes, which don't change: the instance buffer's are added.
    fixed_bytes: u64,
}

impl TerrainGpu {
    /// Group 2's layout: the uniforms in both stages, the textures in both (the fragment stage reads the
    /// layers).
    pub(crate) fn group_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
        let stages = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let texture = |binding, dimension| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: stages,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Uint,
                view_dimension: dimension,
                multisampled: false,
            },
            count: None,
        };
        // The layers' arrays, filtered, read by the main pass's fragment stage alone.
        let layers = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2Array,
                multisampled: false,
            },
            count: None,
        };
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("terrain"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: UNIFORMS_BINDING,
                    visibility: stages,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: NonZeroU64::new(size_of::<GpuTerrainDraw>() as u64),
                    },
                    count: None,
                },
                texture(PAGES_BINDING, wgpu::TextureViewDimension::D2Array),
                texture(COARSE_BINDING, wgpu::TextureViewDimension::D2),
                texture(TABLE_BINDING, wgpu::TextureViewDimension::D2),
                layers(ALBEDO_BINDING),
                layers(NORMAL_BINDING),
                wgpu::BindGroupLayoutEntry {
                    binding: SAMPLER_BINDING,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        })
    }

    /// The textures and buffers for `frame`'s terrain, the coarse map uploaded: refused when its pages are
    /// more layers than the device's texture arrays hold, its coarse map or table wider than its 2D textures, or
    /// its layers' textures of a format or size it can't hold ([`TerrainError::LayerArray`]).
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &TerrainFrame,
        group_layout: &wgpu::BindGroupLayout,
    ) -> Result<Self, TerrainError> {
        let limits = device.limits();
        let side = frame.shape().side();
        let coarse = frame.coarse_size();
        let cells = frame.shape().cells;
        let slots = frame.page_slots();
        let too_large = slots > limits.max_texture_array_layers
            || side > limits.max_texture_dimension_2d
            || coarse.iter().chain(&cells).any(|&size| size > limits.max_texture_dimension_2d);
        if too_large {
            return Err(TerrainError::Device { slots, coarse, cells });
        }
        let held = frame.held_layers() as usize;
        let look = frame.look();
        check_layers(device, "albedo", &look.albedo, held)?;
        check_layers(device, "normal maps", &look.normal, held)?;
        let texture = |label, size: [u32; 3], format| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: size[2] },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        };
        let pages = texture("terrain pages", [side, side, slots], TEXEL_FORMAT);
        let coarse_map = texture("terrain coarse map", [coarse[0], coarse[1], 1], TEXEL_FORMAT);
        let table = texture("terrain page table", [cells[0], cells[1], 1], wgpu::TextureFormat::R32Uint);
        write_texels(
            queue,
            &coarse_map,
            [0, 0, 0],
            coarse,
            TEXEL_BYTES,
            bytemuck::cast_slice(&frame.coarse_texels()),
        );
        write_texels(queue, &table, [0, 0, 0], cells, 4, bytemuck::cast_slice(frame.table()));
        let albedo = layer_array(device, queue, "terrain albedo", &look.albedo, held);
        let normal = layer_array(device, queue, "terrain normal maps", &look.normal, held);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("terrain layers"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: layer_anisotropy(device.adapter_info().device_type),
            ..Default::default()
        });
        let uniforms_buffer = |label| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size_of::<GpuTerrainDraw>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let uniforms = uniforms_buffer("terrain uniforms");
        let held_uniforms = uniforms_buffer("terrain held uniforms");
        let quarter = TerrainFrame::quarter_indices(frame.quarter_squares());
        let indices = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("terrain quarter indices"),
            size: size_of_val(quarter.as_slice()) as u64,
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&indices, 0, bytemuck::cast_slice(&quarter));
        let quarter_edges = TerrainFrame::quarter_edges(frame.quarter_squares());
        let edges = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("terrain quarter edges"),
            size: size_of_val(quarter_edges.as_slice()) as u64,
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&edges, 0, bytemuck::cast_slice(&quarter_edges));
        // Both formats are uncompressed, a texel a block.
        let fixed_bytes = [&pages, &coarse_map, &table]
            .iter()
            .map(|texture| {
                let size = texture.size();
                let texel = u64::from(texture.format().block_copy_size(None).unwrap_or(4));
                u64::from(size.width) * u64::from(size.height) * u64::from(size.depth_or_array_layers) * texel
            })
            .sum::<u64>()
            + layer_bytes(&look.albedo, held)
            + layer_bytes(&look.normal, held)
            + uniforms.size()
            + indices.size()
            + edges.size();
        let view = |texture: &wgpu::Texture, dimension| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(dimension),
                ..Default::default()
            })
        };
        let group = |uniforms: &wgpu::Buffer| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("terrain"),
                layout: group_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: UNIFORMS_BINDING,
                        resource: uniforms.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: PAGES_BINDING,
                        resource: wgpu::BindingResource::TextureView(&view(
                            &pages,
                            wgpu::TextureViewDimension::D2Array,
                        )),
                    },
                    wgpu::BindGroupEntry {
                        binding: COARSE_BINDING,
                        resource: wgpu::BindingResource::TextureView(&view(
                            &coarse_map,
                            wgpu::TextureViewDimension::D2,
                        )),
                    },
                    wgpu::BindGroupEntry {
                        binding: TABLE_BINDING,
                        resource: wgpu::BindingResource::TextureView(&view(
                            &table,
                            wgpu::TextureViewDimension::D2,
                        )),
                    },
                    wgpu::BindGroupEntry {
                        binding: ALBEDO_BINDING,
                        resource: wgpu::BindingResource::TextureView(&view(
                            &albedo,
                            wgpu::TextureViewDimension::D2Array,
                        )),
                    },
                    wgpu::BindGroupEntry {
                        binding: NORMAL_BINDING,
                        resource: wgpu::BindingResource::TextureView(&view(
                            &normal,
                            wgpu::TextureViewDimension::D2Array,
                        )),
                    },
                    wgpu::BindGroupEntry {
                        binding: SAMPLER_BINDING,
                        resource: wgpu::BindingResource::Sampler(&sampler),
                    },
                ],
            })
        };
        let (bind_group, held_group) = (group(&uniforms), group(&held_uniforms));
        let replay = (0..MAX_CASCADES)
            .map(|_| {
                let buffer = uniforms_buffer("terrain replayed uniforms");
                let group = group(&buffer);
                (buffer, group)
            })
            .collect();
        Ok(Self {
            bind_group,
            uniforms,
            held_group,
            held_uniforms,
            held_used: false,
            replay,
            replay_used: false,
            pages,
            coarse: coarse_map,
            table,
            indices,
            index_count: quarter.len() as u32,
            edges,
            edge_count: quarter_edges.len() as u32,
            instances: instance_buffer(device, 256),
            main: Split::default(),
            texels: Vec::new(),
            fixed_bytes,
        })
    }

    /// Copies in the last [`TerrainFrame::prepare`]'s pages (`uploads`), table, uniforms and quarters.
    pub(crate) fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &TerrainFrame,
        uploads: &[(u32, [u32; 2])],
    ) {
        let side = frame.shape().side();
        for &(slot, cell) in uploads {
            frame.page_texels_into(cell, &mut self.texels);
            write_texels(
                queue,
                &self.pages,
                [0, 0, slot],
                [side, side],
                TEXEL_BYTES,
                bytemuck::cast_slice(&self.texels),
            );
        }
        if frame.pages.table_changed {
            let table = bytemuck::cast_slice(frame.table());
            write_texels(queue, &self.table, [0, 0, 0], frame.shape().cells, 4, table);
        }
        let uniforms = frame.uniforms();
        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&uniforms));
        // A balanced refit's first half that kept quarters (M6 S1f): its second half draws them by these.
        if frame.kept_now {
            queue.write_buffer(&self.held_uniforms, 0, bytemuck::bytes_of(&uniforms));
            self.held_used = true;
        }
        // A replayed cascade's (M6 S1g): its patches morph from the eye they were chosen from.
        for (index, eye) in frame.replays.iter().enumerate() {
            if let (Some(eye), Some((buffer, _))) = (eye, self.replay.get(index)) {
                queue.write_buffer(buffer, 0, bytemuck::bytes_of(&frame.uniforms_at(*eye)));
                self.replay_used = true;
            }
        }
        let instances = frame.instances();
        let bytes = size_of_val(instances) as u64;
        if bytes > self.instances.size() {
            self.instances = instance_buffer(device, instances.len().next_power_of_two());
        }
        if !instances.is_empty() {
            queue.write_buffer(&self.instances, 0, bytemuck::cast_slice(instances));
        }
        self.main = frame.main_range();
    }

    /// Writes the tile of the cell `cell` cells from the first as `frame` holds it now (M6 W14b): its rectangle of the
    /// coarse map ([`TerrainFrame::coarse_rect`]) and its page, if one holds it (a page made later reads the tile as
    /// it is then). Nothing else of the terrain's is written. Returns the texels written.
    pub(crate) fn write_tile(&mut self, queue: &wgpu::Queue, frame: &TerrainFrame, cell: [u32; 2]) -> u64 {
        let (origin, size) = frame.coarse_rect(cell);
        let coarse = frame.coarse_texels_in(origin, size);
        write_texels(
            queue,
            &self.coarse,
            [origin[0], origin[1], 0],
            size,
            TEXEL_BYTES,
            bytemuck::cast_slice(&coarse),
        );
        let mut written = coarse.len() as u64;
        if let Some(slot) = frame.page_of(cell) {
            let side = frame.shape().side();
            frame.page_texels_into(cell, &mut self.texels);
            let page = bytemuck::cast_slice(&self.texels);
            write_texels(queue, &self.pages, [0, 0, slot], [side, side], TEXEL_BYTES, page);
            written += self.texels.len() as u64;
        }
        written
    }

    /// What it holds on the GPU, in bytes ([`TerrainStats::gpu_bytes`]).
    pub(crate) fn bytes(&self) -> u64 {
        let held = if self.held_used { self.held_uniforms.size() } else { 0 };
        let replay =
            if self.replay_used { self.replay.iter().map(|(buffer, _)| buffer.size()).sum() } else { 0 };
        self.fixed_bytes + self.instances.size() + held + replay
    }

    /// Draws the main view's quarters through the pipeline `pass` has bound, its group 2 bound here: both lists
    /// (a test's, which binds one pipeline for both).
    #[cfg(test)]
    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_range(pass, self.main.plain.start..self.main.holes.end, Mesh::Triangles, &self.bind_group);
    }

    /// Draws `split`'s two lists through `pipelines`' plain and alpha-tested variant: what it submitted.
    pub(crate) fn draw_split(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipelines: &[wgpu::RenderPipeline; 2],
        split: &Split,
    ) -> PassCounts {
        self.draw_lists(pass, pipelines, split, Mesh::Triangles, &self.bind_group)
    }

    /// Draws `frame`'s cascade `index`'s quarters through `pipelines`, if it casts any, through the group its
    /// quarters morph by: a balanced refit's second half's through its first half's uniforms (M6 S1f), a replayed
    /// cascade's through its own (M6 S1g), any other through the frame's. What it submitted.
    pub(crate) fn draw_cast(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipelines: &[wgpu::RenderPipeline; 2],
        frame: &TerrainFrame,
        index: usize,
    ) -> PassCounts {
        let Some(split) = frame.cast_range(index) else {
            return PassCounts::default();
        };
        // A balanced refit's second half's quarters (M6 S1f), morphing as its first half's frame had them.
        if frame.held_cast == Some(index) {
            return self.draw_split_held(pass, pipelines, &split);
        }
        // A replayed cascade's (M6 S1g), morphing from the eye its map's patches were chosen from.
        if frame.replay(index).is_some() {
            return self.draw_split_replayed(pass, pipelines, &split, index);
        }
        self.draw_split(pass, pipelines, &split)
    }

    /// As [`Self::draw_split`], through the group binding a balanced refit's first half's uniforms (M6 S1f): a
    /// second half's kept quarters.
    fn draw_split_held(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipelines: &[wgpu::RenderPipeline; 2],
        split: &Split,
    ) -> PassCounts {
        self.draw_lists(pass, pipelines, split, Mesh::Triangles, &self.held_group)
    }

    /// As [`Self::draw_split`], through the group binding cascade `index`'s replayed uniforms (M6 S1g): a cascade
    /// drawn again only because the receivers left the region its map was culled to.
    fn draw_split_replayed(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipelines: &[wgpu::RenderPipeline; 2],
        split: &Split,
        index: usize,
    ) -> PassCounts {
        let group = self.replay.get(index).map_or(&self.bind_group, |(_, group)| group);
        self.draw_lists(pass, pipelines, split, Mesh::Triangles, group)
    }

    /// As [`Self::draw_split`], each quarter's edges as line lists through line-list `pipelines` (M6 W13c, the
    /// wireframe debug view's).
    pub(crate) fn draw_split_edges(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipelines: &[wgpu::RenderPipeline; 2],
        split: &Split,
    ) -> PassCounts {
        self.draw_lists(pass, pipelines, split, Mesh::Edges, &self.bind_group)
    }

    fn draw_lists(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipelines: &[wgpu::RenderPipeline; 2],
        split: &Split,
        mesh: Mesh,
        group: &wgpu::BindGroup,
    ) -> PassCounts {
        let mut counts = PassCounts::default();
        for (variant, range) in split.lists() {
            if !range.is_empty() {
                pass.set_pipeline(&pipelines[variant]);
                self.draw_range(pass, range.clone(), mesh, group);
                counts = counts.plus(&self.range_counts(range, mesh));
            }
        }
        counts
    }

    /// Draws the quarters `range` of the buffer as `mesh` through the pipeline `pass` has bound, its group 2 bound
    /// here: the held one (M6 S1f) where `held`.
    fn draw_range(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        range: Range<u32>,
        mesh: Mesh,
        group: &wgpu::BindGroup,
    ) {
        if range.is_empty() {
            return;
        }
        let (indices, count) = match mesh {
            Mesh::Triangles => (&self.indices, self.index_count),
            Mesh::Edges => (&self.edges, self.edge_count),
        };
        pass.set_bind_group(2, group, &[]);
        pass.set_vertex_buffer(0, self.instances.slice(..));
        pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..count, 0, range);
    }

    /// What [`Self::draw_range`] submits for `range` as `mesh`: one call a quarter, of its triangles or its edges'
    /// lines.
    fn range_counts(&self, range: Range<u32>, mesh: Mesh) -> PassCounts {
        if range.is_empty() {
            return PassCounts::default();
        }
        let primitives = match mesh {
            Mesh::Triangles => self.index_count / 3,
            Mesh::Edges => self.edge_count / 2,
        };
        PassCounts::call(range.len() as u32, u64::from(primitives))
    }
}

/// What a draw of the quarters draws of each: its triangles, or their edges as lines (the wireframe's).
#[derive(Clone, Copy, Debug)]
enum Mesh {
    Triangles,
    Edges,
}

fn instance_buffer(device: &wgpu::Device, instances: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("terrain quarters"),
        size: (instances.max(1) * size_of::<QuarterInstance>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// Refuses the first `held` layers of `textures` where the device can't hold them as one array: a format whose
/// features it lacks (BC on a phone, ASTC on most desktops), a side past its 2D textures, or more layers than its
/// arrays.
fn check_layers(
    device: &wgpu::Device,
    slot: &'static str,
    textures: &LayerTextures,
    held: usize,
) -> Result<(), TerrainError> {
    let limits = device.limits();
    let desc = &textures.desc;
    let format = crate::texture::wgpu_format(desc.format);
    let lacking = !device.features().contains(format.required_features());
    let side = desc.width.max(desc.height);
    let layers = held as u32;
    if lacking || side > limits.max_texture_dimension_2d || layers > limits.max_texture_array_layers {
        return Err(TerrainError::LayerArray { slot, format: desc.format, side, layers });
    }
    Ok(())
}

/// The first `held` layers of `textures` as one array, every level written.
fn layer_array(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    textures: &LayerTextures,
    held: usize,
) -> wgpu::Texture {
    let desc = &textures.desc;
    let format = crate::texture::wgpu_format(desc.format);
    let array = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: desc.width, height: desc.height, depth_or_array_layers: held as u32 },
        mip_level_count: desc.mip_level_count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let (block_width, block_height) = desc.format.block_dimensions();
    for layer in 0..held {
        let bytes = textures.layer(layer);
        let mut at = 0;
        for level in 0..desc.mip_level_count {
            let (width, height) = desc.level_extent(level);
            let length = desc.level_byte_len(level) as usize;
            let blocks = [width.div_ceil(block_width), height.div_ceil(block_height)];
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &array,
                    mip_level: level,
                    origin: wgpu::Origin3d { x: 0, y: 0, z: layer as u32 },
                    aspect: wgpu::TextureAspect::All,
                },
                &bytes[at..at + length],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(blocks[0] * desc.format.block_bytes()),
                    rows_per_image: Some(blocks[1]),
                },
                wgpu::Extent3d { width, height, depth_or_array_layers: 1 }.physical_size(format),
            );
            at += length;
        }
    }
    array
}

/// The bytes of the first `held` layers of `textures`.
fn layer_bytes(textures: &LayerTextures, held: usize) -> u64 {
    textures.layers.iter().take(held).map(|layer| layer.len() as u64).sum()
}

/// Writes `bytes`, `size` texels of `texel` bytes, into `texture` from `origin`, `[x, y, layer]`.
fn write_texels(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    origin: [u32; 3],
    size: [u32; 2],
    texel: u32,
    bytes: &[u8],
) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d { x: origin[0], y: origin[1], z: origin[2] },
            aspect: wgpu::TextureAspect::All,
        },
        bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size[0] * texel),
            rows_per_image: Some(size[1]),
        },
        wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
    );
}

/// Terrain as a renderer draws it (`Renderer::set_terrain`): the CPU half, the GPU half and the pipelines, and
/// what those were `built` from (the shader sources' generation and the mesh pipelines' ambient and fog volumes'
/// constants: built again when any moves, a shader edited, a probe grid arrived or fog volumes came, M6 V2).
#[derive(Debug)]
pub(crate) struct TerrainDraw {
    pub frame: TerrainFrame,
    pub gpu: TerrainGpu,
    pub pipelines: crate::pipelines::TerrainPipelines,
    pub built: crate::warm_up::TerrainStamp,
    /// Each cascade's index, frustum and finest level, which the renderer lists here each frame (kept, so a frame
    /// allocates nothing).
    pub casts: Vec<(usize, Frustum, u32)>,
}

impl TerrainDraw {
    /// The CPU half for a frame seen from `eye` within `frustum`, and for each of `cascades`
    /// ([`TerrainFrame::prepare_casts`]), then `lights` given the chosen frame to choose its quarters' light
    /// lists by ([`TerrainFrame::choose_lights`], M6 W13d), and its pages, quarters and uniforms copied in.
    pub(crate) fn prepare(
        &mut self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        (eye, frustum): ([f32; 3], &Frustum),
        (cascades, regions, replays): (&[(usize, Frustum, u32)], &CasterRegions<'_>, &ReplayEyes),
        lights: impl FnOnce(&mut TerrainFrame),
    ) -> TerrainStats {
        let uploads = self.frame.prepare(eye, Some(frustum));
        if self.pipelines.caster.is_some() {
            self.frame.prepare_casts(cascades, (regions, replays));
        }
        lights(&mut self.frame);
        self.gpu.upload(device, queue, &self.frame, &uploads);
        TerrainStats { gpu_bytes: self.gpu.bytes(), ..self.frame.stats() }
    }

    /// Takes new versions of tiles, each by its cell from the first (M6 W14b, [`TerrainFrame::replace_tiles`]), and
    /// writes each one's coarse texels and page, if resident, alone ([`TerrainGpu::write_tile`]). Refused whole for a
    /// cell outside the terrain or a tile not its side's. Returns the tiles written and their texels.
    pub(crate) fn replace_tiles(
        &mut self,
        queue: &wgpu::Queue,
        tiles: Vec<([u32; 2], TerrainTile)>,
    ) -> Result<(u32, u64), TerrainError> {
        let cells = self.frame.replace_tiles(tiles)?;
        let texels = cells.iter().map(|&cell| self.gpu.write_tile(queue, &self.frame, cell)).sum();
        Ok((cells.len() as u32, texels))
    }

    /// Draws cascade `index`'s quarters through the caster pipelines, if it casts any: what it submitted.
    pub(crate) fn draw_cast(&self, pass: &mut wgpu::RenderPass<'_>, index: usize) -> PassCounts {
        let Some(caster) = &self.pipelines.caster else {
            return PassCounts::default();
        };
        self.gpu.draw_cast(pass, caster, &self.frame, index)
    }

    /// Draws the prepared frame's quarters through `pipelines`, the plain one and its alpha-tested variant for
    /// the quarters over a hole, its group 2 bound here: what it submitted.
    pub(crate) fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipelines: &[wgpu::RenderPipeline; 2],
    ) -> PassCounts {
        self.gpu.draw_split(pass, pipelines, &self.frame.main_range())
    }

    /// Draws the prepared frame's quarters' edges through the line-list `pipelines` (M6 W13c, the wireframe debug
    /// view's), as [`Self::draw`] draws their triangles: what it submitted.
    pub(crate) fn draw_edges(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipelines: &[wgpu::RenderPipeline; 2],
    ) -> PassCounts {
        self.gpu.draw_split_edges(pass, pipelines, &self.frame.main_range())
    }
}
