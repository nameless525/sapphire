//! The nature zone's land (M6 W13a): its height anywhere, from the hills, the named areas' shapes, the water's
//! beds and the clearing, and the terrain a cell that stands it in the zone, which the simulation collides with.
//!
//! The land holds one hole (M6 W13c): [`PIT`], a cut at the foot of the cave's mound into a short pit, which the
//! zone's colliders floor and wall ([`super::colliders`]) and the generator lines with rock, so the cut reads as a
//! cave's mouth and never as a view into the void.
//!
//! The land was the generator's while it was only drawn (M6 W1). Since the zone stands on terrain, its heights
//! are the simulation's, so they live here, compiled in with the water and the clearing: the generator writes its
//! tiles from [`tile`], and [`terrain_field`] builds the simulation's field from the same tiles, so the cooked
//! zone's field and this one are the same bytes (`sapphire_pipeline`'s nature tests hold them so).
//!
//! # Determinism
//!
//! Integer hashes, the four operations, `floor`, `round` and `sqrt` only, all on `f32`: every machine computes
//! the same heights, so the same tiles.

use std::sync::OnceLock;

use sapphire_zone::grid::CellCoord;
use sapphire_zone::terrain::{
    CellRange, Control, CookedTerrainField, HeightRange, SPACING, TileFile, metres,
};
use sapphire_zone::water::{WaterBody, WaterShape};

use super::{CELL_SIZE, CLEARING, FLAT_HALF, HALF_EXTENT, WATER_HEIGHT, water};

/// The hills every cell rolls with: fractal value noise.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hills {
    /// From a hill's top to its foot, at most, in metres.
    pub amplitude: f32,
    /// The coarsest octave's cell, in metres.
    pub wavelength: f32,
    pub octaves: u32,
    pub seed: u32,
}

/// The zone's hills: up to 7 m over 160 m, in three octaves.
pub const HILLS: Hills = Hills { amplitude: 7.0, wavelength: 160.0, octaves: 3, seed: 11 };

/// How a named area shapes the hills, strongest at its middle and gone at its edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AreaShape {
    /// The hills as they are.
    Plain,
    /// Sunk this many metres at its middle.
    Bowl(f32),
    /// Raised this many metres at its middle.
    Mound(f32),
    /// Falling this many metres from its west edge to its east, the hills fading out toward the east; its far edges
    /// fall with it, so a slope at the zone's edge ends there and not in a wall.
    Slope(f32),
}

/// A named area of the zone: a rectangle a later package fills, its ground shaped as [`AreaShape`] says. What
/// grows in it and what it's drawn with are the generator's document's (`bench/nature/nature.ron`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub name: &'static str,
    /// Least `(x, z)` and greatest, in metres.
    pub min: [f32; 2],
    pub max: [f32; 2],
    pub shape: AreaShape,
}

/// The named areas, in the order the generator's document lists them: the forest block, the coast, the cave's
/// hill, the valley and the frozen pond. The coast falls 24 m to the east, under the sea (M6 H1b), from 6 m before.
pub const AREAS: [Area; 5] = [
    Area { name: "forest", min: [-1024.0, -640.0], max: [0.0, 384.0], shape: AreaShape::Plain },
    Area { name: "coast", min: [832.0, -640.0], max: [1024.0, 640.0], shape: AreaShape::Slope(24.0) },
    Area { name: "cave", min: [576.0, 416.0], max: [768.0, 608.0], shape: AreaShape::Mound(16.0) },
    Area { name: "valley", min: [448.0, -608.0], max: [768.0, -288.0], shape: AreaShape::Bowl(10.0) },
    Area { name: "frozen_pond", min: [-640.0, 400.0], max: [-320.0, 624.0], shape: AreaShape::Plain },
];

/// What a tile's 16 bits span: from −32 m in steps of exactly 1/1,024 m, so the clearing's 0 m is a whole
/// step (32,768) and its ground meets the colliders' top exactly.
pub const HEIGHTS: HeightRange = HeightRange { min: -32.0, max: 32_767.0 / 1024.0 };

/// The terrain's cells: the whole zone, 32 by 20 of [`CELL_SIZE`].
pub const CELLS: CellRange = CellRange {
    min: [(-HALF_EXTENT[0] / CELL_SIZE) as i32, (-HALF_EXTENT[1] / CELL_SIZE) as i32],
    max: [(HALF_EXTENT[0] / CELL_SIZE) as i32 - 1, (HALF_EXTENT[1] / CELL_SIZE) as i32 - 1],
};

/// A tile's samples a side: a 64 m cell at [`SPACING`], both edges included.
pub const TILE_SIDE: u32 = (CELL_SIZE / SPACING) as u32 + 1;

impl Area {
    /// Whether `at` is in it, its far edges left out.
    #[must_use]
    pub fn contains(&self, at: [f32; 2]) -> bool {
        at[0] >= self.min[0] && at[0] < self.max[0] && at[1] >= self.min[1] && at[1] < self.max[1]
    }

    /// Its middle, `(x, z)`.
    #[must_use]
    pub fn middle(&self) -> [f32; 2] {
        [(self.min[0] + self.max[0]) * 0.5, (self.min[1] + self.max[1]) * 0.5]
    }

    /// How strongly its shape reaches `at`: 1 over its middle half, easing to 0 at its edge.
    fn weight(&self, at: [f32; 2]) -> f32 {
        let middle = self.middle();
        let u = (at[0] - middle[0]).abs() / ((self.max[0] - self.min[0]) * 0.5);
        let v = (at[1] - middle[1]).abs() / ((self.max[1] - self.min[1]) * 0.5);
        1.0 - smoothstep(0.5, 1.0, u.max(v))
    }
}

/// How far `at` is outside the nearest water body's edge, in metres: negative inside one ([`body_reach`]).
#[must_use]
pub fn water_reach(at: [f32; 2]) -> f32 {
    nearest_water(at).0
}

/// [`water_reach`], and the height of that body's surface there: a lake's level, or a river's surface on its
/// nearest leg at the point's place along it, which rises over the fall's upper reach (M6 H3b).
#[must_use]
pub fn nearest_water(at: [f32; 2]) -> (f32, f32) {
    let mut nearest = (f32::MAX, WATER_HEIGHT);
    for body in water() {
        let outside = body_edge(at, &body);
        if outside.0 < nearest.0 {
            nearest = outside;
        }
    }
    nearest
}

/// How far `at` is outside `body`'s edge, in metres: negative inside it (`body_edge`).
#[must_use]
pub fn body_reach(at: [f32; 2], body: &WaterBody) -> f32 {
    body_edge(at, body).0
}

/// How far `at` is outside `body`'s edge, in metres, negative inside it, and the height of its surface there. A
/// lake's edge is its outline, the polygon its volume is; a river's, its banks.
fn body_edge(at: [f32; 2], body: &WaterBody) -> (f32, f32) {
    match &body.shape {
        WaterShape::Lake { outline, height } => (from_outline(at, outline), *height),
        WaterShape::River { points } => points
            .windows(2)
            .map(|leg| {
                let (a, b) = (leg[0], leg[1]);
                let (along, across) = segment(at, [a.at[0], a.at[2]], [b.at[0], b.at[2]]);
                let reach = across - (a.width + (b.width - a.width) * along) * 0.5;
                (reach, a.at[1] + (b.at[1] - a.at[1]) * along)
            })
            .fold((f32::MAX, WATER_HEIGHT), |best, leg| if leg.0 < best.0 { leg } else { best }),
        WaterShape::Ocean { .. } => (f32::MAX, WATER_HEIGHT),
    }
}

/// The land's height at `at`, in metres, before a tile's 16 bits hold it.
#[must_use]
pub fn height(at: [f32; 2]) -> f32 {
    let Hills { amplitude, wavelength, octaves, seed } = HILLS;
    // Fractal value noise: each octave half the last's cell and weight.
    let (mut hills, mut size, mut weight, mut total) = (0.0, wavelength, 1.0, 0.0);
    for octave in 0..octaves {
        hills += weight * value_noise(at[0] / size, at[1] / size, seed ^ hash(octave));
        total += weight;
        size *= 0.5;
        weight *= 0.5;
    }
    let mut height = amplitude * 0.5 * hills / total;
    for area in &AREAS {
        let weight = area.weight(at);
        height += match area.shape {
            AreaShape::Plain => 0.0,
            AreaShape::Bowl(depth) => -depth * weight,
            AreaShape::Mound(rise) => rise * weight,
            AreaShape::Slope(fall) => {
                let east = ((at[0] - area.min[0]) / (area.max[0] - area.min[0])).clamp(0.0, 1.0);
                let closed = (area.min[0]..=area.max[0]).contains(&at[0])
                    && (area.min[1]..=area.max[1]).contains(&at[1]);
                let inside = if closed { 1.0 } else { 0.0 };
                inside * (-fall * east - height * east)
            }
        };
    }
    // Under every body, a bed sloping down from its edge; beside it, a bank rising to the land: the ground meets
    // the surface at the body's edge, so no dry trench lies under a surface drawn to it.
    let (reach, surface) = nearest_water(at);
    let bed = if reach < 0.0 { surface + (0.25 * reach).max(-2.5) } else { surface + 0.1 * reach };
    let wet = 1.0 - smoothstep(0.0, 30.0, reach);
    height = height + (bed - height) * wet;
    // The clearing, flat at 0 over the colliders' ground and easing into the hills past it.
    let [x, z] = CLEARING;
    let out = (at[0] - x).abs().max((at[1] - z).abs()) - FLAT_HALF;
    height * smoothstep(0.0, 24.0, out)
}

/// A cut in the terrain (M6 W13c): every square whose −X −Z sample lies in it, `min` to `max` `(x, z)` in whole
/// metres, far edges left out, has no ground, and a pit [`Pit::depth`] under its lowest rim lies beneath.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pit {
    pub min: [f32; 2],
    pub max: [f32; 2],
    /// From the lowest sample on its rim down to its floor, in metres.
    pub depth: f32,
}

/// The pit at the foot of the cave's mound, on its west side where the ground starts to rise, 8 m square and 3 m
/// under its lowest rim: inside one cell, (9, 8), clear of the mound's top half, where V3's cave can later open its
/// chamber's floor onto it from the east.
pub const PIT: Pit = Pit { min: [580.0, 516.0], max: [588.0, 524.0], depth: 3.0 };

impl Pit {
    /// Whether the square whose −X −Z sample is at `at` is cut.
    #[must_use]
    pub fn cuts(&self, at: [f32; 2]) -> bool {
        at[0] >= self.min[0] && at[0] < self.max[0] && at[1] >= self.min[1] && at[1] < self.max[1]
    }

    /// Its middle, `(x, z)`.
    #[must_use]
    pub fn middle(&self) -> [f32; 2] {
        [(self.min[0] + self.max[0]) * 0.5, (self.min[1] + self.max[1]) * 0.5]
    }

    /// The terrain's height at the sample at `at`, as its tile holds it, in metres.
    #[must_use]
    pub fn ground(at: [f32; 2]) -> f32 {
        metres(quantize(height(at)), HEIGHTS.min, HEIGHTS.max)
    }

    /// The samples along each of its edges, west (−X), east, north (−Z) and south, in order along the edge: where
    /// its walls meet the terrain.
    #[must_use]
    pub fn edges(&self) -> [Vec<[f32; 2]>; 4] {
        let along = |from: f32, to: f32| {
            let steps = ((to - from) / SPACING) as u32;
            (0..=steps).map(move |step| from + step as f32 * SPACING)
        };
        let ([x0, z0], [x1, z1]) = (self.min, self.max);
        [
            along(z0, z1).map(|z| [x0, z]).collect(),
            along(z0, z1).map(|z| [x1, z]).collect(),
            along(x0, x1).map(|x| [x, z0]).collect(),
            along(x0, x1).map(|x| [x, z1]).collect(),
        ]
    }

    /// The lowest sample's height on its rim, in metres.
    #[must_use]
    pub fn rim(&self) -> f32 {
        self.edges().iter().flatten().map(|&at| Self::ground(at)).fold(f32::MAX, f32::min)
    }

    /// Its floor's height, in metres: [`Self::depth`] under its lowest rim.
    #[must_use]
    pub fn floor(&self) -> f32 {
        self.rim() - self.depth
    }
}

/// A height in metres as a tile's 16 bits over [`HEIGHTS`], clamped to them.
#[must_use]
pub fn quantize(height: f32) -> u16 {
    let unit = ((height - HEIGHTS.min) / (HEIGHTS.max - HEIGHTS.min)).clamp(0.0, 1.0);
    (unit * f32::from(u16::MAX)).round() as u16
}

/// The −X −Z corner of `cell`, in metres.
fn corner(cell: CellCoord) -> [f32; 2] {
    [cell.x as f32 * CELL_SIZE, cell.z as f32 * CELL_SIZE]
}

/// `cell`'s tile: [`height`] at each sample, quantized, and a hole at each square [`PIT`] cuts. Its control map is
/// otherwise every sample's layer 0, its tint white and its cover bare: those are the look's, which the generator
/// writes over, keeping the holes; the simulation reads only heights and holes. Two tiles agree on the edge they share, since each sample's height is its
/// place's in the world.
#[must_use]
pub fn tile(cell: CellCoord) -> TileFile {
    let mut tile = TileFile::filled(TILE_SIDE, Control::default(), [255; 4], 0, [0, 0]);
    let [x, z] = corner(cell);
    for j in 0..TILE_SIDE {
        for i in 0..TILE_SIDE {
            let at = (j * TILE_SIDE + i) as usize;
            let place = [x + i as f32 * SPACING, z + j as f32 * SPACING];
            tile.heights[at] = quantize(height(place));
            // A square's bits are its −X −Z sample's: a tile's last row and column start none.
            if i + 1 < TILE_SIDE && j + 1 < TILE_SIDE && PIT.cuts(place) {
                tile.control[at] = Control { hole: true, ..Control::default() }.pack();
            }
        }
    }
    tile
}

/// The simulation's terrain: every cell's [`tile`], by ascending cell, as the zone's cook builds it from the
/// generated tiles. Built once a process (about 2.7 million heights), then cloned.
#[must_use]
pub fn terrain_field() -> CookedTerrainField {
    static FIELD: OnceLock<CookedTerrainField> = OnceLock::new();
    FIELD
        .get_or_init(|| {
            let tiles: Vec<(CellCoord, TileFile)> = CELLS.iter().map(|cell| (cell, tile(cell))).collect();
            CookedTerrainField::of_tiles(TILE_SIDE, HEIGHTS, tiles.iter().map(|(cell, tile)| (*cell, tile)))
        })
        .clone()
}

/// Value noise at `(x, z)` in lattice cells, from -1 to 1: each lattice point's value an integer hash, eased
/// between by a smoothstep.
#[must_use]
pub fn value_noise(x: f32, z: f32, salt: u32) -> f32 {
    let (fx, fz) = (x.floor(), z.floor());
    let (ix, iz) = (fx as i32, fz as i32);
    let corner = |dx: i32, dz: i32| {
        2.0 * unit(seed(&[salt, ix.wrapping_add(dx) as u32, iz.wrapping_add(dz) as u32])) - 1.0
    };
    let (tx, tz) = (smoothstep(0.0, 1.0, x - fx), smoothstep(0.0, 1.0, z - fz));
    let top = corner(0, 0) + (corner(1, 0) - corner(0, 0)) * tx;
    let bottom = corner(0, 1) + (corner(1, 1) - corner(0, 1)) * tx;
    top + (bottom - top) * tz
}

/// A smooth step from 0 at `from` to 1 at `to`.
#[must_use]
pub fn smoothstep(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How far along the segment from `a` to `b` the nearest point to `at` is, as a share, and how far `at` is from
/// it.
#[must_use]
pub fn segment(at: [f32; 2], a: [f32; 2], b: [f32; 2]) -> (f32, f32) {
    let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
    let length = dx * dx + dz * dz;
    let along = if length > 0.0 {
        (((at[0] - a[0]) * dx + (at[1] - a[1]) * dz) / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (along, distance(at, [a[0] + dx * along, a[1] + dz * along]))
}

/// How far `at` is outside the closed polygon `outline`, in metres: negative inside it (by crossings).
#[must_use]
pub fn from_outline(at: [f32; 2], outline: &[[f32; 2]]) -> f32 {
    let mut inside = false;
    let mut nearest = f32::MAX;
    for (k, &a) in outline.iter().enumerate() {
        let b = outline[(k + 1) % outline.len()];
        nearest = nearest.min(segment(at, a, b).1);
        if (a[1] > at[1]) != (b[1] > at[1]) && at[0] < a[0] + (at[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1]) {
            inside = !inside;
        }
    }
    if inside { -nearest } else { nearest }
}

/// The distance between two points.
#[must_use]
pub fn distance(a: [f32; 2], b: [f32; 2]) -> f32 {
    ((a[0] - b[0]) * (a[0] - b[0]) + (a[1] - b[1]) * (a[1] - b[1])).sqrt()
}

/// A 32-bit integer hash (Wellons' lowbias32), the generator's noise's.
#[must_use]
pub fn hash(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    x
}

/// `values` folded through [`hash`] into one seed.
#[must_use]
pub fn seed(values: &[u32]) -> u32 {
    values.iter().fold(0x9e37_79b9, |seed, &value| hash(seed ^ value))
}

/// A seed as a share from 0 to just under 1, exactly on every machine.
#[must_use]
pub fn unit(seed: u32) -> f32 {
    (seed >> 8) as f32 / (1u32 << 24) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every height the zone's land reaches is inside [`HEIGHTS`] with room to spare, so no tile clamps; the
    /// clearing is 0 m exactly, a whole step.
    #[test]
    fn the_land_fits_its_heights_and_the_clearing_is_a_whole_step() {
        let field = terrain_field();
        let (mut low, mut high) = (u16::MAX, 0);
        for cell in &field.cells {
            for &value in &cell.heights {
                (low, high) = (low.min(value), high.max(value));
            }
        }
        assert!(low > 1024 && high < u16::MAX - 1024, "{low}..{high}");
        assert_eq!(quantize(0.0), 32_768);
        assert_eq!(metres(32_768, HEIGHTS.min, HEIGHTS.max), 0.0);
        let [x, z] = CLEARING;
        assert_eq!(field.height_at(x, z), Some(0.0));
        assert_eq!(field.height_at(x + FLAT_HALF - 0.5, z - FLAT_HALF + 0.5), Some(0.0));
    }

    /// The sea (M6 H1b) lies a metre under every low of the land but the coast's east, where the beach runs down
    /// into it: from 900 m east, the coast walk's line, the ground stands over it, and by the zone's edge it is
    /// 10 m under, with no wall at the edge.
    #[test]
    fn only_the_coast_falls_under_the_sea() {
        let [half_x, half_z] = HALF_EXTENT;
        let coast = AREAS.iter().find(|area| area.name == "coast").expect("a coast");
        let mut lowest = f32::MAX;
        for j in 0..=(2.0 * half_z / 4.0) as i32 {
            for i in 0..=(2.0 * half_x / 4.0) as i32 {
                let at = [-half_x + i as f32 * 4.0, -half_z + j as f32 * 4.0];
                if !(coast.min[0]..=coast.max[0]).contains(&at[0]) {
                    lowest = lowest.min(height(at));
                }
            }
        }
        assert!(lowest > super::super::SEA_HEIGHT + 1.0, "the land's lowest off the coast is {lowest} m");
        for z in [-600.0, 0.0, 600.0] {
            assert!(height([900.0, z]) > super::super::SEA_HEIGHT + 2.0, "the coast walk at {z}");
            assert!(height([1024.0, z]) < super::super::SEA_HEIGHT - 9.0, "the zone's edge at {z}");
            assert!((height([1024.0, z]) - height([1020.0, z])).abs() < 1.0, "a wall at the edge at {z}");
        }
    }

    /// Every area is a rectangle inside the zone, clear of the clearing, whose ground the fight's colliders hold
    /// flat.
    #[test]
    fn the_areas_are_inside_the_zone_and_clear_of_the_clearing() {
        let [half_x, half_z] = HALF_EXTENT;
        let (fight, far) = (
            [CLEARING[0] - FLAT_HALF, CLEARING[1] - FLAT_HALF],
            [CLEARING[0] + FLAT_HALF, CLEARING[1] + FLAT_HALF],
        );
        for area in &AREAS {
            let Area { name, min, max, .. } = *area;
            assert!(min[0] >= -half_x && min[1] >= -half_z && max[0] <= half_x && max[1] <= half_z, "{name}");
            assert!(min[0] < max[0] && min[1] < max[1], "{name}");
            let over = min[0] < far[0] && max[0] > fight[0] && min[1] < far[1] && max[1] > fight[1];
            assert!(!over, "{name} reaches the clearing");
        }
    }

    /// The pit (M6 W13c) is the field's one cut: its 64 squares, all in one cell, at the foot of the cave's mound
    /// clear of its top and of the clearing, its rim within a few metres' rise and its floor its depth under the
    /// lowest of it.
    #[test]
    fn the_pit_is_the_fields_one_cut_at_the_mounds_foot() {
        let field = terrain_field();
        let mut cut = Vec::new();
        for cell in &field.cells {
            let [x, z] = cell.coord.map(|coord| coord as f32 * CELL_SIZE);
            for j in 0..TILE_SIDE - 1 {
                for i in 0..TILE_SIDE - 1 {
                    let square = (j * (TILE_SIDE - 1) + i) as usize;
                    if cell.holes[square / 32] >> (square % 32) & 1 == 1 {
                        cut.push((cell.coord, [x + i as f32, z + j as f32]));
                    }
                }
            }
        }
        assert_eq!(cut.len(), 64, "8 m square");
        assert!(cut.iter().all(|(coord, at)| *coord == [9, 8] && PIT.cuts(*at)), "{cut:?}");
        let cave = AREAS.iter().find(|area| area.name == "cave").expect("the cave's mound");
        let middle = PIT.middle();
        assert!(cave.contains(middle) && cave.weight(middle) < 0.5, "at the mound's foot");
        let rims: Vec<f32> = PIT.edges().iter().flatten().map(|&at| Pit::ground(at)).collect();
        let (low, high) =
            rims.iter().fold((f32::MAX, f32::MIN), |(low, high), &rim| (low.min(rim), high.max(rim)));
        eprintln!("the pit's rim from {low} to {high} m, its floor at {}", PIT.floor());
        assert_eq!(PIT.rim(), low);
        assert!(high - low < 6.0, "{low}..{high}");
        assert_eq!(PIT.floor(), low - PIT.depth);
    }

    /// The field covers the zone a tile a cell, by ascending cell, and two tiles agree on their shared edge.
    #[test]
    fn the_field_is_a_tile_a_cell_and_its_seams_agree() {
        let field = terrain_field();
        assert_eq!(field.cells.len(), 32 * 20);
        assert_eq!(field.side, TILE_SIDE);
        let coords: Vec<[i32; 2]> = field.cells.iter().map(|cell| cell.coord).collect();
        let mut sorted = coords.clone();
        sorted.sort_unstable();
        assert_eq!(coords, sorted);
        let (west, east) = (tile(CellCoord { x: 2, z: 3 }), tile(CellCoord { x: 3, z: 3 }));
        let (north, south) = (west.clone(), tile(CellCoord { x: 2, z: 4 }));
        let last = TILE_SIDE - 1;
        for k in 0..TILE_SIDE {
            assert_eq!(west.height(last, k), east.height(0, k));
            assert_eq!(north.height(k, last), south.height(k, 0));
        }
    }
}
