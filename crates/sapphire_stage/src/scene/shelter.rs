//! The shelter about the camera (M6 W6): the zone's streamed shelter tiles of the cell the eye stands over and its
//! eight neighbours, laid into the one map the renderer's precipitation reads (`FramePacket::precipitation`), in
//! the world's space. Laid again only when the eye crosses into another cell or one of the nine tiles comes in, goes
//! or is reloaded; otherwise a frame shares the map it had. The window reaches one cell past the eye's, so in a zone
//! whose cells are under 14 m (rain's box reaches 14 m from the eye, snow's 12) a drop past it falls as in the open.

use std::sync::Arc;

use sapphire_assets::{AssetId, AssetServer};
use sapphire_math::Vec3;
use sapphire_render::ShelterMap;
use sapphire_world::streaming::Streamer;
use sapphire_zone::shelter::{self, decode_height, encode_height};
use sapphire_zone::{ArchivedShelterTile, ArchivedZonePresentation};

/// Cells a side of the window.
const SIDE: i32 = 3;

/// What was laid last: the zone, the eye's cell, its place in the world, and which of the nine tiles were in, each
/// by where its bytes stand (0 for none), so a tile hot reload gives new bytes lays the map again.
type Laid = (AssetId, [i32; 2], [u32; 3], [usize; (SIDE * SIDE) as usize]);

/// The shelter about the camera. See the [module docs](self).
#[derive(Default)]
pub(super) struct ShelterWindow {
    laid: Option<Laid>,
    map: Option<Arc<ShelterMap>>,
}

impl ShelterWindow {
    /// The map as last laid, if any tile was in.
    pub(super) fn map(&self) -> Option<&Arc<ShelterMap>> {
        self.map.as_ref()
    }

    /// Lays nothing: a scene with no zone, or one whose rain and snow are off.
    pub(super) fn clear(&mut self) {
        self.laid = None;
        self.map = None;
    }

    /// Follows the eye at `eye` (in the zone's space) over `zone`, whose origin stands at `-stand` in the world,
    /// streamed by `streamer`.
    pub(super) fn follow<P>(
        &mut self,
        zone: (AssetId, &ArchivedZonePresentation),
        streamer: &Streamer<P>,
        server: &AssetServer,
        eye: Vec3,
        stand: Vec3,
    ) {
        let (id, presentation) = zone;
        let Some(texel) = presentation.shelter.as_ref().map(|shelter| shelter.texel.to_native()) else {
            self.clear();
            return;
        };
        let cell_size = presentation.cell_size.to_native();
        self.lay((id, cell_size, texel), eye, stand, |coord| streamer.shelter_tile(coord, server));
    }

    /// Lays the window about `eye` over the zone `id` of `cell_size` m cells and `texel` m shelter texels, each
    /// cell's tile as `tile_at` finds it: what [`Self::follow`] does once it has the zone's numbers.
    fn lay<'a>(
        &mut self,
        (id, cell_size, texel): (AssetId, f32, f32),
        eye: Vec3,
        stand: Vec3,
        tile_at: impl Fn([i32; 2]) -> Option<&'a ArchivedShelterTile>,
    ) {
        let Some(side) = shelter::side(cell_size, texel) else {
            self.clear();
            return;
        };
        let centre = [(eye.x / cell_size).floor() as i32, (eye.z / cell_size).floor() as i32];
        let mut tiles: [Option<&ArchivedShelterTile>; (SIDE * SIDE) as usize] =
            [None; (SIDE * SIDE) as usize];
        for (index, tile) in tiles.iter_mut().enumerate() {
            let (dx, dz) = (index as i32 % SIDE - 1, index as i32 / SIDE - 1);
            *tile = tile_at([centre[0] + dx, centre[1] + dz]);
        }
        let present = tiles.map(|tile| {
            tile.filter(|tile| tile.side.to_native() == side)
                .map_or(0, |tile| std::ptr::from_ref::<ArchivedShelterTile>(tile) as usize)
        });
        let laid = (id, centre, stand.to_array().map(f32::to_bits), present);
        if self.laid == Some(laid) {
            return;
        }
        self.laid = Some(laid);
        if present.iter().all(|&present| present == 0) {
            self.map = None;
            return;
        }
        let size = side * SIDE as u32;
        let origin =
            [(centre[0] - 1) as f32 * cell_size - stand.x, (centre[1] - 1) as f32 * cell_size - stand.z];
        let mut map = ShelterMap::open(origin, 1.0 / texel, size);
        let lift = f64::from(stand.y);
        for (index, tile) in tiles.iter().enumerate() {
            let Some(tile) = tile.filter(|_| present[index] != 0) else { continue };
            let (column, row) = ((index as i32 % SIDE) as u32 * side, (index as i32 / SIDE) as u32 * side);
            for j in 0..side {
                let start = ((row + j) * size + column) as usize;
                let line = &mut map.heights[start..start + side as usize];
                for (i, out) in (0..side).zip(line.iter_mut()) {
                    let units = tile.at(i, j);
                    // In the world's space: the zone's heights less its stand's.
                    *out = match lift == 0.0 {
                        true => units,
                        false => encode_height(decode_height(units).map(|height| f64::from(height) - lift)),
                    };
                }
            }
        }
        self.map = Some(Arc::new(map));
    }
}

#[cfg(test)]
mod tests {
    use sapphire_assets::material::AlignedVec;
    use sapphire_zone::ShelterTile;
    use sapphire_zone::shelter::OPEN;

    use super::*;

    const ZONE: AssetId = AssetId::from_bytes([0x51; 16]);
    /// 16 m cells of 4 m texels: 4 texels a side.
    const NUMBERS: (AssetId, f32, f32) = (ZONE, 16.0, 4.0);

    /// A cooked tile of `cell`, every texel `height` m.
    fn tile(cell: [i32; 2], height: f64) -> AlignedVec {
        let grid = sapphire_zone::Grid { cell_size: 16.0 };
        let coord = sapphire_zone::CellCoord { x: cell[0], z: cell[1] };
        ShelterTile::rasterize(grid, coord, 4.0, |_, _| Some(height)).to_cooked().expect("cooks")
    }

    /// The tiles of `cells`, cooked, by their cells.
    fn tiles(cells: &[([i32; 2], f64)]) -> Vec<([i32; 2], AlignedVec)> {
        cells.iter().map(|&(cell, height)| (cell, tile(cell, height))).collect()
    }

    fn finder<'a>(
        tiles: &'a [([i32; 2], AlignedVec)],
    ) -> impl Fn([i32; 2]) -> Option<&'a ArchivedShelterTile> + 'a {
        move |coord| {
            let (_, bytes) = tiles.iter().find(|(cell, _)| *cell == coord)?;
            Some(ShelterTile::read(bytes).expect("reads"))
        }
    }

    fn eye(x: f32, z: f32) -> Vec3 {
        Vec3::new(x, 1.7, z)
    }

    #[test]
    fn it_lays_the_nine_cells_about_the_eye_and_shares_the_map_while_nothing_changes() {
        let tiles = tiles(&[([0, 0], 3.0), ([1, 1], 5.0)]);
        let mut window = ShelterWindow::default();
        window.lay(NUMBERS, eye(8.0, 8.0), Vec3::ZERO, finder(&tiles));
        let map = Arc::clone(window.map().expect("a tile is in"));
        // The eye's cell (0, 0) is the middle of three: the window runs from cell (-1, -1).
        assert_eq!((map.origin, map.size, map.texels_per_meter), ([-16.0, -16.0], 12, 0.25));
        assert_eq!(map.height_at(8.0, 8.0), Some(3.0));
        assert_eq!(map.height_at(24.0, 24.0), Some(5.0));
        // A cell with no tile is open sky.
        assert_eq!(map.height_at(-8.0, 8.0), None);
        assert_eq!(map.heights[0], OPEN);
        // Another frame in the same cell, the eye moved within it: the same map.
        window.lay(NUMBERS, eye(12.0, 2.0), Vec3::ZERO, finder(&tiles));
        assert!(Arc::ptr_eq(window.map().expect("in"), &map), "shared, not laid again");
    }

    #[test]
    fn crossing_a_cell_edge_lays_it_again_about_the_new_cell() {
        let tiles = tiles(&[([0, 0], 3.0), ([2, 0], 7.0)]);
        let mut window = ShelterWindow::default();
        window.lay(NUMBERS, eye(15.9, 8.0), Vec3::ZERO, finder(&tiles));
        let before = Arc::clone(window.map().expect("in"));
        assert_eq!(before.height_at(40.0, 8.0), None, "cell (2, 0) is past the window");
        window.lay(NUMBERS, eye(16.1, 8.0), Vec3::ZERO, finder(&tiles));
        let after = window.map().expect("in");
        assert!(!Arc::ptr_eq(after, &before));
        assert_eq!(after.origin, [0.0, -16.0]);
        assert_eq!((after.height_at(8.0, 8.0), after.height_at(40.0, 8.0)), (Some(3.0), Some(7.0)));
    }

    #[test]
    fn a_tile_reloaded_to_new_bytes_lays_it_again() {
        let first = tiles(&[([0, 0], 3.0)]);
        let mut window = ShelterWindow::default();
        window.lay(NUMBERS, eye(8.0, 8.0), Vec3::ZERO, finder(&first));
        let before = Arc::clone(window.map().expect("in"));
        // The same cell's tile at new bytes, as a hot reload hands it.
        let reloaded = tiles(&[([0, 0], 4.0)]);
        window.lay(NUMBERS, eye(8.0, 8.0), Vec3::ZERO, finder(&reloaded));
        let after = window.map().expect("in");
        assert!(!Arc::ptr_eq(after, &before), "laid again");
        assert_eq!(after.height_at(8.0, 8.0), Some(4.0));
    }

    #[test]
    fn no_tile_in_the_window_lays_no_map_and_a_stand_lowers_the_heights() {
        let tiles = tiles(&[([0, 0], 3.0)]);
        let mut window = ShelterWindow::default();
        window.lay(NUMBERS, eye(100.0, 100.0), Vec3::ZERO, finder(&tiles));
        assert!(window.map().is_none(), "no tile about the eye: open everywhere");
        // A zone standing 1 m up: its 3 m roof is 2 m up in the world, its cells moved by the stand.
        window.lay(NUMBERS, eye(8.0, 8.0), Vec3::new(10.0, 1.0, 0.0), finder(&tiles));
        let map = window.map().expect("in");
        assert_eq!(map.height_at(-2.0, 8.0), Some(2.0));
        // A texel that doesn't divide the cell lays nothing.
        window.lay((ZONE, 16.0, 5.0), eye(8.0, 8.0), Vec3::ZERO, finder(&tiles));
        assert!(window.map().is_none());
    }
}
