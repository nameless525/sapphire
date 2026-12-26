//! Which tiles are resident as pages (see the [module docs](super#pages-pages)): a fixed set of slots, one tile
//! each, filled with every tile within reach of the eye and given back past a margin.

use super::{TerrainError, TerrainSettings, TerrainShape};

/// How much farther than its reach a resident tile stays: a tile is given back once its cell lies past
/// `reach × PAGE_RETURN`, so an eye walking along a cell's edge doesn't upload it every other frame.
pub const PAGE_RETURN: f32 = 1.25;

/// No slot: what [`Pages::table`] holds for a tile that isn't resident.
pub const NO_PAGE: u32 = u32::MAX;

/// A terrain's page slots and which tile each holds.
#[derive(Clone, Debug)]
pub struct Pages {
    shape: TerrainShape,
    reach: f32,
    /// Each slot's cell, from the terrain's first, if it holds one.
    slots: Vec<Option<[u32; 2]>>,
    /// Each cell's slot, row after row along +Z, or [`NO_PAGE`]: what the vertex stage reads a page by.
    table: Vec<u32>,
    /// The GPU needs the new table even on a frame that only gave pages back.
    pub(super) table_changed: bool,
    /// What [`Self::follow`] uploaded last: each slot and the cell it now holds.
    uploads: Vec<(u32, [u32; 2])>,
}

/// How far either side of a vertex's sample the slope rule reads heights, in metres: terrain_fetch.wgsl's
/// `TERRAIN_SLOPE_REACH` (M6 W21; a test holds the two equal).
pub(super) const SLOPE_REACH: f32 = 4.0;

/// [`SLOPE_REACH`] in samples `spacing` metres apart, as `terrain_slope_samples` has it: the power of two at or
/// under it, at least one.
pub(super) fn slope_samples(spacing: f32) -> u32 {
    1 << ((SLOPE_REACH / spacing) as u32).max(1).ilog2()
}

impl Pages {
    /// The slots for `shape` on `settings`: as many as [`Self::needed`], refused when that's more than the
    /// tier's [`TerrainSettings::pages`].
    pub fn new(shape: TerrainShape, settings: &TerrainSettings) -> Result<Self, TerrainError> {
        shape.validate()?;
        let needed = Self::needed(&shape, settings);
        if needed > settings.pages {
            return Err(TerrainError::Pages { budget: settings.pages, needed, cell_size: shape.cell_size });
        }
        let cells = (shape.cells[0] * shape.cells[1]) as usize;
        Ok(Self {
            shape,
            reach: Self::reach(&shape, settings),
            slots: vec![None; needed as usize],
            table: vec![NO_PAGE; cells],
            table_changed: false,
            uploads: Vec::new(),
        })
    }

    /// How far from the eye, horizontally, a tile must be resident: the levels that read pages reach as far
    /// as the last of them's range and its node's diagonal, and past it the normals a step and the slope rule
    /// 4 m (`SLOPE_REACH`, M6 W21).
    #[must_use]
    pub fn reach(shape: &TerrainShape, settings: &TerrainSettings) -> f32 {
        let last = settings.coarse_level - 1;
        settings.range(shape.spacing, last)
            + std::f32::consts::SQRT_2 * settings.side(shape.spacing, last)
            + shape.spacing * (1u32 << last).max(slope_samples(shape.spacing)) as f32
    }

    /// The most tiles that can lie within [`Self::reach`] × [`PAGE_RETURN`] of one point on `shape`'s cells:
    /// the slots a view needs so it never lacks a page.
    #[must_use]
    pub fn needed(shape: &TerrainShape, settings: &TerrainSettings) -> u32 {
        let across = 2.0 * Self::reach(shape, settings) * PAGE_RETURN / shape.cell_size;
        let per_axis = across.floor() as u32 + 2;
        shape.cells.map(|cells| cells.min(per_axis)).iter().product()
    }

    /// Makes every tile within reach of `eye` (`[x, z]`) resident, giving back those past the margin first, and
    /// returns what it uploaded: each slot and the cell it now holds, which the caller copies in before the
    /// frame draws.
    pub fn follow(&mut self, eye: [f32; 2]) -> &[(u32, [u32; 2])] {
        self.uploads.clear();
        self.table_changed = false;
        if !eye.into_iter().all(f32::is_finite) {
            return &self.uploads;
        }
        let keep = self.reach * PAGE_RETURN;
        for slot in 0..self.slots.len() {
            if let Some(cell) = self.slots[slot]
                && self.distance(cell, eye) > keep
            {
                self.slots[slot] = None;
                let index = self.index(cell);
                self.table[index] = NO_PAGE;
                self.table_changed = true;
            }
        }
        let size = self.shape.cell_size;
        let corner = self.shape.corner();
        let window = [0, 1].map(|axis| {
            let reach = |at: f32| ((at - corner[axis]) / size).floor();
            let last = self.shape.cells[axis] as f32 - 1.0;
            let low = reach(eye[axis] - self.reach).clamp(0.0, last) as u32;
            let high = reach(eye[axis] + self.reach).clamp(0.0, last) as u32;
            (low, high)
        });
        let mut free = 0;
        for z in window[1].0..=window[1].1 {
            for x in window[0].0..=window[0].1 {
                let cell = [x, z];
                if self.table[self.index(cell)] != NO_PAGE || self.distance(cell, eye) > self.reach {
                    continue;
                }
                // Enough slots for every tile within the margin is what `new` held the budget to.
                while self.slots.get(free).is_some_and(Option::is_some) {
                    free += 1;
                }
                let Some(slot) = self.slots.get_mut(free) else { return &self.uploads };
                *slot = Some(cell);
                self.table_changed = true;
                let index = self.index(cell);
                self.table[index] = free as u32;
                self.uploads.push((free as u32, cell));
            }
        }
        &self.uploads
    }

    /// Each cell's slot, row after row along +Z, or [`NO_PAGE`].
    #[must_use]
    pub fn table(&self) -> &[u32] {
        &self.table
    }

    /// How many slots there are.
    #[must_use]
    pub fn slots(&self) -> u32 {
        self.slots.len() as u32
    }

    /// How many tiles are resident.
    #[must_use]
    pub fn resident(&self) -> u32 {
        self.slots.iter().filter(|slot| slot.is_some()).count() as u32
    }

    fn index(&self, cell: [u32; 2]) -> usize {
        (cell[1] * self.shape.cells[0] + cell[0]) as usize
    }

    /// From `eye` to the nearest point of `cell`, horizontally.
    fn distance(&self, cell: [u32; 2], eye: [f32; 2]) -> f32 {
        let corner = self.shape.corner();
        let size = self.shape.cell_size;
        let gap = |axis: usize| {
            let low = corner[axis] + cell[axis] as f32 * size;
            (low - eye[axis]).max(eye[axis] - (low + size)).max(0.0)
        };
        (gap(0).powi(2) + gap(1).powi(2)).sqrt()
    }
}
