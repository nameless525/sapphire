//! Shelter (M6 W6): where rain and snow stop, a cell at a time. A zone whose weather plan may show a state that
//! lets rain or snow fall cooks a [`ShelterTile`] for each of its cells (`town.shelter.2.-1.sshelter`), a sub-asset
//! its presentation names outside the digest ([`CookedZoneShelter`]), which streams with the cell's mesh. A cell the
//! zone doesn't list, as it holds nothing, has one too if a mesh of the next one reaches it, a roof over the edge, and
//! that streams by itself. A zone cooked before those were names only its own cells' and reads as it did.
//!
//! # A tile
//!
//! A square of texels over its cell, from the cell's −X, −Z corner, [`DESKTOP_TEXEL`] apart on the desktop cook
//! and [`MOBILE_TEXEL`] on the mobile one, row-major with `i` along +X and `j` along +Z. Each texel holds the height
//! of the highest static occluder over its centre: the highest face the zone draws that looks up, its places'
//! merged meshes and its instances as its reflection probes see them (a roof, an awning, a bridge, a canopy, the
//! ground where nothing stands over it), not its colliders, which leave a roof out wherever nothing walks on it.
//! Encoded in a `u16` as [`encode_height`] says: 0 is open sky (nothing under it at all), and any other value is
//! `ceil(height × 32) + 32,768`, so a texel holds −1,024 m to +1,024 m in 1/32 m steps, rounded up so a drop
//! never falls through a roof's top. A cook writes heights by `f64` products and sums with no root, so the same
//! meshes cook the same bytes on every machine and any number of threads ([`ShelterTile::rasterize`]).
//!
//! # What reads it
//!
//! The renderer's precipitation (`sapphire_render::precipitation`), through the stage, which lays the tiles of
//! the cells about the camera into one texture of the same encoding: a drop below its texel's height is under
//! cover, collapses and splashes on the top. `frame.wgsl`'s `shelter_height` and `shelter_exposure` read it for
//! whatever else asks whether a point is under the sky (W7, W9, G4, V5).

use bevy_reflect::TypePath;
use sapphire_reflect::Versioned;
use sapphire_serialize::AssetId;
use sapphire_serialize::cooked::AlignedVec;

use crate::document::ZoneError;
use crate::grid::{CellCoord, Grid};

/// Conventional file extension for a cooked shelter tile.
pub const SHELTER_EXTENSION: &str = "sshelter";

/// A texel's side on the desktop cook, in metres.
pub const DESKTOP_TEXEL: f32 = 0.5;

/// A texel's side on the mobile cook, in metres.
pub const MOBILE_TEXEL: f32 = 1.0;

/// The encoded value of open sky: nothing under the texel at all.
pub const OPEN: u16 = 0;

/// What height 0 encodes to.
pub const ZERO: u16 = 32_768;

/// Encoded steps a metre.
pub const UNITS_PER_METER: f64 = 32.0;

/// The most texels a tile's side may hold: a 512 m cell at 0.5 m.
pub const MAX_SIDE: u32 = 1024;

/// The ID's part a cell's tile is named by, under its zone's.
#[must_use]
pub fn shelter_part(cell: CellCoord) -> String {
    format!("shelter/{}/{}", cell.x, cell.z)
}

/// `height` in metres as a texel holds it (see the [module docs](self)): rounded up to the next step, held to what
/// a `u16` above [`OPEN`] can say. None is open sky.
#[must_use]
pub fn encode_height(height: Option<f64>) -> u16 {
    let Some(height) = height.filter(|height| height.is_finite()) else {
        return OPEN;
    };
    let units = (height * UNITS_PER_METER).ceil() + f64::from(ZERO);
    units.clamp(1.0, f64::from(u16::MAX)) as u16
}

/// A texel's height in metres, as [`encode_height`] wrote it: none for open sky.
#[must_use]
pub fn decode_height(units: u16) -> Option<f32> {
    (units != OPEN).then(|| ((f64::from(units) - f64::from(ZERO)) / UNITS_PER_METER) as f32)
}

/// A cell's shelter, cooked (`.sshelter`): see the [module docs](self). An rkyv archive read in place.
#[derive(Clone, Debug, Default, PartialEq, TypePath, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
#[type_path = "sapphire::zone"]
pub struct ShelterTile {
    /// The cell's `[x, z]`.
    pub coord: [i32; 2],
    /// The cell's −X, −Z corner, in the zone's space.
    pub origin: [f32; 2],
    /// A texel's side, in metres.
    pub texel: f32,
    /// Texels a side.
    pub side: u32,
    /// `side × side` encoded heights, row-major from the origin.
    pub heights: Vec<u16>,
}

impl Versioned for ShelterTile {
    /// 1: M6 W6.
    const VERSION: u32 = 1;
}

impl ShelterTile {
    /// The tile of `cell` of `grid` at `texel` metres, each texel's height the `highest` occluder over its centre
    /// (none: open sky). Texels go in row order, each its own question, so the bytes are whatever `highest` says
    /// and nothing of the order or the threads.
    ///
    /// # Panics
    ///
    /// If `texel` doesn't divide the cell into at most [`MAX_SIDE`] texels a side: a cook checks the zone's grid
    /// before it plans a tile.
    #[must_use]
    pub fn rasterize(
        grid: Grid,
        cell: CellCoord,
        texel: f32,
        highest: impl Fn(f64, f64) -> Option<f64>,
    ) -> Self {
        let side = side(grid.cell_size, texel).expect("a cell a whole number of texels a side");
        let origin = [cell.x as f32 * grid.cell_size, cell.z as f32 * grid.cell_size];
        let mut heights = Vec::with_capacity((side * side) as usize);
        for j in 0..side {
            for i in 0..side {
                let (x, z) = centre(origin, texel, i, j);
                heights.push(encode_height(highest(x, z)));
            }
        }
        Self { coord: [cell.x, cell.z], origin, texel, side, heights }
    }

    pub fn to_cooked(&self) -> Result<AlignedVec, ZoneError> {
        Ok(sapphire_serialize::to_cooked(self)?)
    }

    /// Reads cooked bytes in place, checking the envelope, the archive and every value a reader leans on.
    pub fn read(bytes: &[u8]) -> Result<&ArchivedShelterTile, ZoneError> {
        let tile = sapphire_serialize::access::<Self>(bytes)?;
        tile.validate()?;
        Ok(tile)
    }
}

/// Whether a cell holds a whole tile on each supported cook.
pub fn check_grid(grid: Grid) -> Result<(), String> {
    for texel in [DESKTOP_TEXEL, MOBILE_TEXEL] {
        if side(grid.cell_size, texel).is_none() {
            return Err(format!(
                "a {} m cell isn't a whole number of {texel} m shelter texels",
                grid.cell_size
            ));
        }
    }
    Ok(())
}

/// Texels a side of a cell `cell_size` metres across at `texel`: none unless a whole number, 1 to [`MAX_SIDE`].
#[must_use]
pub fn side(cell_size: f32, texel: f32) -> Option<u32> {
    if !(cell_size.is_finite() && texel.is_finite() && texel > 0.0) {
        return None;
    }
    let side = f64::from(cell_size) / f64::from(texel);
    (side.fract() == 0.0 && (1.0..=f64::from(MAX_SIDE)).contains(&side)).then_some(side as u32)
}

/// Texel `(i, j)`'s centre, from `origin` at `texel` metres: what a cook asks the height at.
#[must_use]
pub fn centre(origin: [f32; 2], texel: f32, i: u32, j: u32) -> (f64, f64) {
    let at = |origin: f32, index: u32| f64::from(origin) + (f64::from(index) + 0.5) * f64::from(texel);
    (at(origin[0], i), at(origin[1], j))
}

impl ArchivedShelterTile {
    /// Whether its side is one, its heights fill it, and its texel and origin are finite.
    fn validate(&self) -> Result<(), ZoneError> {
        let (texel, side) = (self.texel.to_native(), self.side.to_native());
        let origin = [self.origin[0].to_native(), self.origin[1].to_native()];
        if !(texel.is_finite() && texel > 0.0) || !origin.iter().all(|value| value.is_finite()) {
            return Err(ZoneError::invalid("shelter", "its texel or origin isn't a finite one"));
        }
        if side == 0 || side > MAX_SIDE {
            return Err(ZoneError::invalid("shelter", format!("{side} texels a side is no tile")));
        }
        if self.heights.len() != (side * side) as usize {
            let problem = format!("{} heights don't fill {side} × {side} texels", self.heights.len());
            return Err(ZoneError::invalid("shelter", problem));
        }
        Ok(())
    }

    /// The encoded height of texel `(i, j)`: open past the tile.
    #[must_use]
    pub fn at(&self, i: u32, j: u32) -> u16 {
        let side = self.side.to_native();
        if i >= side || j >= side {
            return OPEN;
        }
        self.heights[(j * side + i) as usize].to_native()
    }
}

/// A zone's shelter (M6 W6): its texel on the cook that wrote it and a tile for each of its cells, and for each its
/// meshes reach that it doesn't list.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedZoneShelter {
    /// A texel's side, in metres: [`DESKTOP_TEXEL`] or [`MOBILE_TEXEL`].
    pub texel: f32,
    /// The tiles, by ascending `[x, z]`.
    pub cells: Vec<CookedShelterCell>,
}

/// A cell's shelter tile, a sub-asset of the zone (`town.shelter.2.-1.sshelter`).
#[derive(Clone, Copy, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedShelterCell {
    /// `[x, z]`.
    pub coord: [i32; 2],
    pub tile: AssetId,
}

impl ArchivedCookedZoneShelter {
    /// The tile of the cell at `coord`, if it has one.
    #[must_use]
    pub fn tile_of(&self, coord: [i32; 2]) -> Option<AssetId> {
        let key = |cell: &ArchivedCookedShelterCell| [cell.coord[0].to_native(), cell.coord[1].to_native()];
        let index = self.cells.binary_search_by(|cell| key(cell).cmp(&coord)).ok()?;
        Some(self.cells[index].tile)
    }
}

/// Whether a cooked zone's shelter can be read: a texel that divides its cells, its tiles by ascending cell, each
/// once.
pub(crate) fn validate(presentation: &crate::ArchivedZonePresentation) -> Result<(), ZoneError> {
    let Some(shelter) = presentation.shelter.as_ref() else {
        return Ok(());
    };
    let (cell_size, texel) = (presentation.cell_size.to_native(), shelter.texel.to_native());
    if side(cell_size, texel).is_none() {
        let problem = format!("a {texel} m texel doesn't divide a {cell_size} m cell");
        return Err(ZoneError::invalid("shelter", problem));
    }
    let coords = shelter.cells.iter().map(|cell| [cell.coord[0].to_native(), cell.coord[1].to_native()]);
    let coords: Vec<[i32; 2]> = coords.collect();
    if !coords.windows(2).all(|pair| pair[0] < pair[1]) {
        return Err(ZoneError::invalid("shelter", "its tiles aren't by ascending cell, each once"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heights_round_up_to_a_step_and_open_sky_is_zero() {
        assert_eq!(encode_height(None), OPEN);
        assert_eq!(encode_height(Some(f64::NAN)), OPEN);
        assert_eq!(encode_height(Some(0.0)), ZERO);
        assert_eq!(encode_height(Some(0.01)), ZERO + 1, "a step up, never below the top");
        assert_eq!(encode_height(Some(-0.01)), ZERO, "rounded up");
        assert_eq!(encode_height(Some(1.0e6)), u16::MAX);
        assert_eq!(encode_height(Some(-1.0e6)), 1, "held above open sky");
        assert_eq!(decode_height(encode_height(Some(3.5))), Some(3.5));
        assert_eq!(decode_height(OPEN), None);
    }

    #[test]
    fn a_side_is_a_whole_number_of_texels() {
        assert_eq!(side(64.0, DESKTOP_TEXEL), Some(128));
        assert_eq!(side(64.0, MOBILE_TEXEL), Some(64));
        assert_eq!(side(10.0, 3.0), None);
        assert_eq!(side(1024.0, 0.5), None, "past the most a side holds");
        assert_eq!(side(64.0, 0.0), None);
    }

    #[test]
    fn a_tile_reads_back_and_a_short_one_is_refused() {
        let grid = Grid { cell_size: 8.0 };
        let tile =
            ShelterTile::rasterize(grid, CellCoord { x: -1, z: 2 }, 1.0, |x, z| (x > -4.0).then_some(z));
        assert_eq!((tile.side, tile.origin), (8, [-8.0, 16.0]));
        let bytes = tile.to_cooked().expect("writes");
        let read = ShelterTile::read(&bytes).expect("reads");
        assert_eq!(read.at(0, 0), OPEN, "x = -7.5 is open");
        assert_eq!(read.at(7, 1), encode_height(Some(17.5)));
        assert_eq!(read.at(8, 0), OPEN, "past the tile");
        let mut short = tile.clone();
        short.heights.pop();
        let message = ShelterTile::read(&short.to_cooked().expect("writes")).expect_err("short").to_string();
        assert!(message.contains("don't fill"), "{message}");
    }
}
