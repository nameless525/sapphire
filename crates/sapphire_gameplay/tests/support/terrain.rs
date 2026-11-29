//! A zone's terrain for the simulation's tests (M6 W12b), as a cook writes its simulation's field: two by two
//! cells of 16 m at 1 m, rolling, with a cliff 6 m high along x = 24 and a 3 m × 2 m hole in cell (0, 0).

#![allow(dead_code, reason = "not every test binary that shares this module stands on terrain")]

use sapphire_serialize::rkyv::{self, rancor, util::AlignedVec};
use sapphire_zone::terrain::{ArchivedCookedTerrainField, CookedFieldCell, CookedTerrainField, hole_words};

/// A cell's samples a side.
pub const SIDE: u32 = 17;

/// What a height of 0 and of 65,535 are, in metres.
pub const RANGE: [f32; 2] = [-16.0, 48.0];

/// The hole's squares in cell (0, 0), as `[first, past]` along X and along Z.
pub const HOLE: [[u32; 2]; 2] = [[4, 7], [4, 6]];

/// The ground at `(x, z)` in the world, in metres, before its heights are rounded to 16 bits.
pub fn ground(x: f32, z: f32) -> f32 {
    let hills = 0.02 * (x - 12.0) * (x - 12.0) - 0.015 * (z - 20.0) * (z - 20.0) + 0.1 * z;
    8.0 + hills + if x >= 24.0 { 6.0 } else { 0.0 }
}

/// The field, its cells by ascending `[x, z]`.
pub fn field() -> CookedTerrainField {
    let quantize = |height: f32| {
        let unit = ((height - RANGE[0]) / (RANGE[1] - RANGE[0])).clamp(0.0, 1.0);
        (unit * f32::from(u16::MAX)).round() as u16
    };
    let cells = [[0, 0], [0, 1], [1, 0], [1, 1]]
        .into_iter()
        .map(|coord: [i32; 2]| {
            let origin = coord.map(|k| (k * (SIDE as i32 - 1)) as f32);
            let heights = (0..SIDE)
                .flat_map(|j| (0..SIDE).map(move |i| (i, j)))
                .map(|(i, j)| quantize(ground(origin[0] + i as f32, origin[1] + j as f32)))
                .collect();
            let mut holes = vec![0u32; hole_words(SIDE)];
            if coord == [0, 0] {
                for j in HOLE[1][0]..HOLE[1][1] {
                    for i in HOLE[0][0]..HOLE[0][1] {
                        let square = (j * (SIDE - 1) + i) as usize;
                        holes[square / 32] |= 1 << (square % 32);
                    }
                }
            }
            CookedFieldCell { coord, heights, holes }
        })
        .collect();
    CookedTerrainField { spacing: 1.0, side: SIDE, height_min: RANGE[0], height_max: RANGE[1], cells }
}

/// [`field`], as a cook's bytes.
pub fn cooked() -> AlignedVec {
    rkyv::to_bytes::<rancor::Error>(&field()).expect("a field writes")
}

/// The field in `bytes`, from [`cooked`].
pub fn archived(bytes: &AlignedVec) -> &ArchivedCookedTerrainField {
    rkyv::access::<ArchivedCookedTerrainField, rancor::Error>(bytes).expect("a field reads")
}
