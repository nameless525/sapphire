//! The nature zone's land (M6 W13a): its height anywhere, from the hills, the named areas' shapes, the water's
//! beds and the clearing, and the terrain a cell that stands it in the zone, which the simulation collides with.
//!
//! The land holds one hole (M6 W13c): [`PIT`], a cut at the foot of the cave's mound into a short pit, which the
//! zone's colliders floor and wall ([`super::colliders`]) and the generator lines with rock, so the cut reads as a
//! cave's mouth and never as a view into the void.
//!
//! The land was the generator's while it was only drawn (M6 W1). Since the zone stands on terrain, its heights
//! are the simulation's, so they live here, compiled in with the water and the clearing: the generator writes its
//! tiles from [`tile_with`], and [`terrain_field`] uses [`tile`] with the same heights, so the cooked
//! zone's field and this one are the same bytes (`sapphire_pipeline`'s nature tests hold them so).
//!
//! # Determinism
//!
//! Integer hashes, the four operations, `floor`, `round` and `sqrt` only, all on `f32`: every machine computes
//! the same heights, so the same tiles.

use std::sync::{LazyLock, OnceLock};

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
    static BODIES: OnceLock<Vec<WaterBody>> = OnceLock::new();
    let mut nearest = (f32::MAX, WATER_HEIGHT);
    for body in BODIES.get_or_init(water) {
        let outside = body_edge(at, body);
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

/// The land's height at `at`, in metres, before a tile's 16 bits hold it: W13a's land ([`base_height`]), shaped
/// since M6 W22 into the falls' cliff, the valley's terraces and floor, the coast's points and the rim of hills at
/// the zone's edge (`shaped`), each of them nothing on a path or over the probes' ground ([`free`]), where the
/// land stands as it did, to the bit.
#[must_use]
pub fn height(at: [f32; 2]) -> f32 {
    let ground = hills_and_areas(at);
    let (reach, surface) = nearest_water(at);
    let original = clear(at, wet(ground, reach, surface));
    let shaping = shaped(at, reach);
    let step = cliff(at, ground, reach, original);
    if shaping == 0.0 && step == 0.0 {
        return original;
    }
    let whole = whole_from(shaping);
    let nearest = kept_distance(at, whole);
    original
        + shaping * smoothstep(PATH_KEPT, whole, nearest)
        + step * smoothstep(PATH_KEPT, PATH_FREE, nearest)
}

/// The land as M6 W13a made it, unshaped: the hills, the areas, the water's beds and banks and the clearing. What
/// [`height`] keeps on the paths and over the probes' ground.
#[must_use]
pub fn base_height(at: [f32; 2]) -> f32 {
    let (reach, surface) = nearest_water(at);
    clear(at, wet(hills_and_areas(at), reach, surface))
}

/// The hills, shaped by each named area.
fn hills_and_areas(at: [f32; 2]) -> f32 {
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
    height
}

/// `height` under and beside the water whose nearest edge is `reach` metres away and whose surface stands at
/// `surface`: under every body, a bed sloping down from its edge; beside it, a bank rising to the land. The ground
/// meets the surface at the body's edge, so no dry trench lies under a surface drawn to it.
fn wet(height: f32, reach: f32, surface: f32) -> f32 {
    let bed = if reach < 0.0 { surface + (0.25 * reach).max(-2.5) } else { surface + 0.1 * reach };
    let wet = 1.0 - smoothstep(0.0, 30.0, reach);
    height + (bed - height) * wet
}

/// `height` over the clearing: flat at 0 over the colliders' ground and easing into the hills past it.
fn clear(at: [f32; 2], height: f32) -> f32 {
    let [x, z] = CLEARING;
    let out = (at[0] - x).abs().max((at[1] - z).abs()) - FLAT_HALF;
    height * smoothstep(0.0, 24.0, out)
}

/// The paths through the zone (M6 W22): where the land stands as W13a made it, so the walks laid along them
/// (`bench/nature/nature.ron`'s, each one of these, point for point), the lamps beside the nature walk and what
/// stands on them hold. Each `(x, z)` in turn.
pub const PATHS: [(&str, &[[f32; 2]]); 22] = [
    (
        "walk",
        &[
            [200.0, -420.0],
            [225.0, -330.0],
            [250.0, -220.0],
            [300.0, -80.0],
            [340.0, 40.0],
            [365.0, 150.0],
            [370.0, 235.0],
            [335.0, 300.0],
            [322.0, 330.0],
        ],
    ),
    (
        "forest",
        &[
            [-16.0, -100.0],
            [-120.0, -140.0],
            [-260.0, -90.0],
            [-420.0, -160.0],
            [-600.0, -120.0],
            [-800.0, -200.0],
        ],
    ),
    ("overlook", &[[40.0, -118.0], [24.0, -120.0]]),
    // The overlook's half turn in place (M6 W25), a half circle of radius 1 m about (24, -119): no shaping
    // reaches within 300 m of it, so it moves no land.
    (
        "overlook_turn",
        &[
            [24.0, -118.0],
            [23.98691, -118.000084],
            [23.973824, -118.00034],
            [23.96074, -118.00077],
            [23.947664, -118.00137],
            [23.934597, -118.002144],
            [23.921541, -118.00308],
            [23.908499, -118.004196],
            [23.895472, -118.00548],
            [23.882463, -118.006935],
            [23.869474, -118.00855],
            [23.856506, -118.010345],
            [23.843567, -118.012314],
            [23.83065, -118.01444],
            [23.817764, -118.01675],
            [23.80491, -118.01922],
            [23.792088, -118.02185],
            [23.779303, -118.02466],
            [23.766556, -118.02763],
            [23.753847, -118.03077],
            [23.74118, -118.03407],
            [23.72856, -118.037544],
            [23.715984, -118.04118],
            [23.703459, -118.04498],
            [23.690983, -118.04894],
            [23.67856, -118.05307],
            [23.666193, -118.05736],
            [23.653883, -118.061806],
            [23.641632, -118.06642],
            [23.629442, -118.07119],
            [23.617317, -118.07612],
            [23.605255, -118.08121],
            [23.593264, -118.08646],
            [23.58134, -118.09186],
            [23.569489, -118.09741],
            [23.55771, -118.10313],
            [23.54601, -118.10899],
            [23.534386, -118.11501],
            [23.52284, -118.121185],
            [23.51138, -118.1275],
            [23.5, -118.13397],
            [23.488707, -118.140594],
            [23.4775, -118.14736],
            [23.466385, -118.154274],
            [23.45536, -118.16133],
            [23.44443, -118.16853],
            [23.433594, -118.17587],
            [23.422855, -118.18336],
            [23.412214, -118.19099],
            [23.401674, -118.198746],
            [23.39124, -118.20665],
            [23.380905, -118.21468],
            [23.37068, -118.222855],
            [23.360561, -118.231155],
            [23.350552, -118.23959],
            [23.340654, -118.24816],
            [23.33087, -118.25685],
            [23.3212, -118.26568],
            [23.311646, -118.27463],
            [23.30221, -118.2837],
            [23.292892, -118.29289],
            [23.283697, -118.30221],
            [23.274626, -118.311646],
            [23.265676, -118.3212],
            [23.256855, -118.33087],
            [23.24816, -118.34065],
            [23.239594, -118.350555],
            [23.231157, -118.36056],
            [23.222855, -118.37068],
            [23.214684, -118.380905],
            [23.206648, -118.391235],
            [23.198746, -118.40167],
            [23.190983, -118.41222],
            [23.183357, -118.42285],
            [23.175875, -118.43359],
            [23.16853, -118.44443],
            [23.16133, -118.45536],
            [23.154272, -118.466385],
            [23.14736, -118.4775],
            [23.140594, -118.48871],
            [23.133974, -118.5],
            [23.127504, -118.511375],
            [23.121183, -118.52284],
            [23.115011, -118.534386],
            [23.108994, -118.54601],
            [23.103127, -118.55771],
            [23.097416, -118.56949],
            [23.091858, -118.58134],
            [23.086454, -118.59326],
            [23.08121, -118.605255],
            [23.07612, -118.61732],
            [23.07119, -118.62944],
            [23.06642, -118.64163],
            [23.06181, -118.653885],
            [23.05736, -118.66619],
            [23.05307, -118.67856],
            [23.048943, -118.69099],
            [23.04498, -118.70346],
            [23.04118, -118.71599],
            [23.037544, -118.72856],
            [23.034075, -118.74118],
            [23.03077, -118.753845],
            [23.02763, -118.766556],
            [23.024658, -118.779305],
            [23.021852, -118.79209],
            [23.019215, -118.80491],
            [23.016745, -118.817764],
            [23.014444, -118.83065],
            [23.012312, -118.84357],
            [23.01035, -118.85651],
            [23.008554, -118.86948],
            [23.006931, -118.88246],
            [23.005478, -118.89547],
            [23.004194, -118.9085],
            [23.003082, -118.92154],
            [23.002142, -118.93459],
            [23.00137, -118.94766],
            [23.00077, -118.96074],
            [23.000343, -118.97382],
            [23.000086, -118.98691],
            [23.0, -119.0],
            [23.000086, -119.01309],
            [23.000343, -119.02618],
            [23.00077, -119.03926],
            [23.00137, -119.05234],
            [23.002142, -119.06541],
            [23.003082, -119.07846],
            [23.004194, -119.0915],
            [23.005478, -119.10453],
            [23.006931, -119.11754],
            [23.008554, -119.13052],
            [23.01035, -119.14349],
            [23.012312, -119.15643],
            [23.014444, -119.16935],
            [23.016745, -119.182236],
            [23.019215, -119.19509],
            [23.021852, -119.20791],
            [23.024658, -119.220695],
            [23.02763, -119.233444],
            [23.03077, -119.246155],
            [23.034075, -119.25882],
            [23.037544, -119.27144],
            [23.04118, -119.28401],
            [23.04498, -119.29654],
            [23.048943, -119.30901],
            [23.05307, -119.32144],
            [23.05736, -119.33381],
            [23.06181, -119.346115],
            [23.06642, -119.35837],
            [23.07119, -119.37056],
            [23.07612, -119.38268],
            [23.08121, -119.394745],
            [23.086454, -119.40674],
            [23.091858, -119.41866],
            [23.097416, -119.43051],
            [23.103127, -119.44229],
            [23.108994, -119.45399],
            [23.115011, -119.465614],
            [23.121183, -119.47716],
            [23.127504, -119.488625],
            [23.133974, -119.5],
            [23.140594, -119.51129],
            [23.14736, -119.5225],
            [23.154272, -119.533615],
            [23.16133, -119.54464],
            [23.16853, -119.55557],
            [23.175875, -119.56641],
            [23.183357, -119.57715],
            [23.190983, -119.58778],
            [23.198746, -119.59833],
            [23.206648, -119.608765],
            [23.214684, -119.619095],
            [23.222855, -119.62932],
            [23.231157, -119.63944],
            [23.239594, -119.649445],
            [23.24816, -119.65935],
            [23.256855, -119.66913],
            [23.265676, -119.6788],
            [23.274626, -119.688354],
            [23.283697, -119.69779],
            [23.292892, -119.70711],
            [23.30221, -119.7163],
            [23.311646, -119.72537],
            [23.3212, -119.73432],
            [23.33087, -119.74315],
            [23.340654, -119.75184],
            [23.350552, -119.76041],
            [23.360561, -119.768845],
            [23.37068, -119.777145],
            [23.380905, -119.78532],
            [23.39124, -119.79335],
            [23.401674, -119.801254],
            [23.412214, -119.80901],
            [23.422855, -119.81664],
            [23.433594, -119.82413],
            [23.44443, -119.83147],
            [23.45536, -119.83867],
            [23.466385, -119.845726],
            [23.4775, -119.85264],
            [23.488707, -119.859406],
            [23.5, -119.86603],
            [23.51138, -119.8725],
            [23.52284, -119.878815],
            [23.534386, -119.88499],
            [23.54601, -119.89101],
            [23.55771, -119.89687],
            [23.569489, -119.90259],
            [23.58134, -119.90814],
            [23.593264, -119.91354],
            [23.605255, -119.91879],
            [23.617317, -119.92388],
            [23.629442, -119.92881],
            [23.641632, -119.93358],
            [23.653883, -119.938194],
            [23.666193, -119.94264],
            [23.67856, -119.94693],
            [23.690983, -119.95106],
            [23.703459, -119.95502],
            [23.715984, -119.95882],
            [23.72856, -119.962456],
            [23.74118, -119.96593],
            [23.753847, -119.96923],
            [23.766556, -119.97237],
            [23.779303, -119.97534],
            [23.792088, -119.97815],
            [23.80491, -119.98078],
            [23.817764, -119.98325],
            [23.83065, -119.98556],
            [23.843567, -119.987686],
            [23.856506, -119.989655],
            [23.869474, -119.99145],
            [23.882463, -119.993065],
            [23.895472, -119.99452],
            [23.908499, -119.995804],
            [23.921541, -119.99692],
            [23.934597, -119.997856],
            [23.947664, -119.99863],
            [23.96074, -119.99923],
            [23.973824, -119.99966],
            [23.98691, -119.999916],
            [24.0, -120.0],
        ],
    ),
    ("afar", &[[120.0, -118.0], [110.0, -120.0]]),
    ("edge", &[[6.0, -40.0], [6.0, -160.0]]),
    ("shore_edge", &[[826.0, -40.0], [826.0, -160.0]]),
    ("falls", &[[247.0, -420.0], [245.1, -420.6]]),
    ("pit", &[[584.0, 540.0], [584.0, 527.0]]),
    (
        "trail",
        &[
            [-400.0, 460.0],
            [-382.0, 460.0],
            [-382.0, 457.5],
            [-600.0, 457.5],
            [-600.0, 600.0],
            [-360.0, 600.0],
            [-360.0, 457.5],
        ],
    ),
    ("coast", &[[900.0, -560.0], [900.0, 560.0]]),
    ("coast_dive", &[[850.0, 0.0], [1010.0, 0.0]]),
    ("lake_shore", &[[406.0, 141.0], [409.0, 141.5]]),
    ("valley", &[[470.0, -300.0], [560.0, -400.0], [608.0, -448.0], [680.0, -520.0], [740.0, -590.0]]),
    ("cave", &[[632.0, 512.0], [660.0, 512.0], [676.0, 512.0], [684.0, 512.0]]),
    ("cave_mouth", &[[672.0, 290.0], [672.0, 380.0], [672.0, 440.0]]),
    ("pond", &[[-560.0, 512.0], [-521.0, 512.0]]),
    ("tufts", &[[322.5, -64.0], [322.7, -32.4], [323.5, -22.9]]),
    ("vines", &[[-498.0, -126.0], [-504.0, -127.0]]),
    ("ridge", &[[-644.0, -118.0], [-660.0, -120.0]]),
    (
        "day",
        &[
            [740.0, -590.0],
            [680.0, -520.0],
            [608.0, -448.0],
            [560.0, -400.0],
            [600.0, -290.0],
            [610.0, 300.0],
            [600.0, 512.0],
            [632.0, 512.0],
            [660.0, 512.0],
            [684.0, 512.0],
            [632.0, 512.0],
            [560.0, 470.0],
            [-560.0, 470.0],
            [-560.0, 512.0],
            [-521.0, 512.0],
            [-525.0, 460.0],
            [250.0, 360.0],
            [322.0, 330.0],
            [335.0, 300.0],
            [370.0, 235.0],
            [372.0, 160.0],
        ],
    ),
    (
        "all",
        &[
            [320.0, 352.0],
            [0.0, 370.0],
            [-200.0, 150.0],
            [-400.0, 380.0],
            [-560.0, 470.0],
            [-560.0, 512.0],
            [-521.0, 512.0],
            [-525.0, 460.0],
            [560.0, 470.0],
            [600.0, 512.0],
            [632.0, 512.0],
            [660.0, 512.0],
            [684.0, 512.0],
            [632.0, 512.0],
            [610.0, 300.0],
            [600.0, -290.0],
            [560.0, -400.0],
            [608.0, -448.0],
            [680.0, -520.0],
            [740.0, -590.0],
            [880.0, -300.0],
            [900.0, 0.0],
            [1010.0, 0.0],
        ],
    ),
];

/// How far from a path the land stands as it did, and by how far its shaping has come in whole at the least, in
/// metres: a path's tread and the corridor trees keep, then a bank of a dozen metres or more ([`BANK_GRADE`]).
pub const PATH_KEPT: f32 = 4.0;
pub const PATH_FREE: f32 = 16.0;

/// The steepest the bank between a path's kept land and its shaped land stands, rise over run (about 18 degrees):
/// the bank widens past [`PATH_FREE`] with the shaping it climbs, so a path under the rim or through the valley's
/// terraces runs in a shallow dip, never a trench (line 47's review of W22).
pub const BANK_GRADE: f32 = 0.325;

/// The probe grid's ground, least `(x, z)` and greatest (`bench/nature/nature.ron`'s `probe_grid`): the lake, its
/// shore and the clearing, whose land the shaping leaves as it was.
pub const PROBED: ([f32; 2], [f32; 2]) = ([256.0, 96.0], [544.0, 376.0]);

/// How much of `shaping`, the metres the rim, the terraces and the points add at `at`, the land there takes: none
/// within [`PATH_KEPT`] of a path or over [`PROBED`], all of it [`PATH_FREE`] out or as far as the bank needs to
/// stay at [`BANK_GRADE`], easing between. The ease is a smoothstep, whose steepest is 1.5 times its mean. The
/// falls' cliff eases over the fixed [`PATH_FREE`] (`free(at, 0.0)`): it is a cliff, and the nature walk's start
/// and the falls' viewpoint stand by it, so a wider bank would flatten the shelf H8b's fall stands on.
#[must_use]
pub fn free(at: [f32; 2], shaping: f32) -> f32 {
    let whole = whole_from(shaping);
    smoothstep(PATH_KEPT, whole, kept_distance(at, whole))
}

/// How far from a path the shaping `shaping` comes in whole ([`free`]).
fn whole_from(shaping: f32) -> f32 {
    PATH_KEPT + (1.5 * shaping.abs() / BANK_GRADE).max(PATH_FREE - PATH_KEPT)
}

/// Skip a whole path before testing its legs. In particular, the overlook's turn fits in two metres
/// but has hundreds of legs. Growing the box by the same reach as each leg keeps every candidate.
struct PathBounds {
    min: [f32; 2],
    max: [f32; 2],
}

static PATH_BOUNDS: LazyLock<[PathBounds; PATHS.len()]> = LazyLock::new(|| {
    PATHS.map(|(_, path)| {
        let mut bounds = PathBounds { min: [f32::MAX; 2], max: [f32::MIN; 2] };
        for &[x, z] in path {
            bounds.min = [bounds.min[0].min(x), bounds.min[1].min(z)];
            bounds.max = [bounds.max[0].max(x), bounds.max[1].max(z)];
        }
        bounds
    })
});

/// How far `at` is from the nearest path or from [`PROBED`], in metres, or any distance at `within` or more where
/// none is nearer: 0 over the probes' ground.
fn kept_distance(at: [f32; 2], within: f32) -> f32 {
    let (min, max) = PROBED;
    let outside = (min[0] - at[0]).max(at[0] - max[0]).max(min[1] - at[1]).max(at[1] - max[1]);
    let mut nearest = outside.max(0.0);
    if outside <= 0.0 {
        return 0.0;
    }
    for ((_, path), bounds) in PATHS.iter().zip(PATH_BOUNDS.iter()) {
        let reach = within.min(nearest);
        if at[0] < bounds.min[0] - reach
            || at[0] > bounds.max[0] + reach
            || at[1] < bounds.min[1] - reach
            || at[1] > bounds.max[1] + reach
        {
            continue;
        }
        for leg in path.windows(2) {
            let (a, b) = (leg[0], leg[1]);
            // A leg's box, grown by the reach that counts: most legs are passed by here.
            let reach = within.min(nearest);
            if at[0] < a[0].min(b[0]) - reach
                || at[0] > a[0].max(b[0]) + reach
                || at[1] < a[1].min(b[1]) - reach
                || at[1] > a[1].max(b[1]) + reach
            {
                continue;
            }
            nearest = nearest.min(segment(at, a, b).1);
        }
    }
    nearest
}

/// The rim of hills along the zone's edge (M6 W22): up to [`RIM_RISE`] metres at the edge, rising over the outer
/// [`RIM_WIDTH`] metres, in swells and ridges, so the edge stands behind a skyline and the far ring's foot dips
/// under it. It falls away toward the coast's sea, and from the water, where the river leaves the zone through a
/// gap of its own.
pub const RIM_RISE: f32 = 16.0;
pub const RIM_WIDTH: f32 = 120.0;

/// The falls' cliff (M6 W22): the river's upper reach stands on a shelf [`FALL_DROP`](super::FALL_DROP) over the
/// rest, ending in one step across the river at its lip ([`cliff_step`]), so the water goes over a ledge of rock,
/// the pool at its foot.
pub struct Cliff {
    /// The fall's lip `(x, z)` and the way the river runs over it, a unit vector.
    pub lip: [f32; 2],
    pub along: [f32; 2],
    /// How far either side of the river the shelf stands whole, west and east, then how far past that it fades.
    pub west: f32,
    pub east: f32,
    pub fade: f32,
    /// The pool at its foot: its middle `(x, z)`, its radius and how much deeper than the river's bed it lies.
    pub pool: [f32; 2],
    pub pool_radius: f32,
    pub pool_depth: f32,
}

/// How far down the river the cliff's step falls from its shelf to the land below, in metres, from the step's line
/// ([`cliff_step`]). Over the river that line is the lip's, so the upper reach stands on its bed to the brink and
/// none of it hangs over air (M6 Z3: the step stood 2 m upstream before, leaving the reach's last 2 m over
/// a hollow 4 m high that the simulation read as the reach's water). The step falls past the lip faster than the
/// sheet does, on the desktops' 1 m samples and the phones' 2 m, so no ground crosses its surface
/// (`the_falls_reach_stands_on_its_bed_to_the_lip_and_its_sheet_clears_the_step`).
pub const CLIFF_STEP: f32 = 1.0;

/// The falls' cliff: 14 m to the west of the river whole, where the nature walk's start keeps its ground, 28 m
/// to the east, fading over 10 m more; the pool 4 m below the lip, 7 m across and 2 m deeper than the bed.
pub const CLIFF: Cliff = Cliff {
    lip: [226.0, -428.0],
    along: [0.447_213_6, 0.894_427_2],
    west: 14.0,
    east: 28.0,
    fade: 10.0,
    pool: [227.8, -424.4],
    pool_radius: 7.0,
    pool_depth: 2.0,
};

/// A rocky point running from the coast's sand east into the sea (M6 W22): its ridge along `z`, wandering
/// [`POINT_WANDER`] metres either way, from `from` east to `to` at the zone's edge, rising to `rise` metres over the
/// beach and `half_width` either side of its ridge.
pub struct Point {
    pub z: f32,
    pub from: f32,
    pub to: f32,
    pub rise: f32,
    pub half_width: f32,
    pub salt: u32,
}

/// How far a point's ridge wanders north and south, in metres.
pub const POINT_WANDER: f32 = 10.0;

/// The coast's two points, north and south of the beach the coast's dive walks down, both east of the coast walk.
pub const POINTS: [Point; 2] = [
    Point { z: -380.0, from: 916.0, to: 1024.0, rise: 16.0, half_width: 24.0, salt: 0x7031 },
    Point { z: 300.0, from: 916.0, to: 1024.0, rise: 14.0, half_width: 20.0, salt: 0x7032 },
];

/// The valley's terraces (M6 W22): its bowl's sides in [`TERRACES`] steps, each falling evenly over the last
/// [`RISER`] of its width, a face of rock at about 50 degrees past W21's blend from grass, and its floor in swells
/// up to [`FLOOR_SWELL`] metres over the bowl's.
pub const TERRACES: f32 = 3.0;
pub const RISER: f32 = 0.14;
pub const FLOOR_SWELL: f32 = 3.0;

/// What the shaping but the falls' cliff (`cliff`) adds to the land at `at`, the nearest water's edge `reach`
/// metres away ([`height`]).
fn shaped(at: [f32; 2], reach: f32) -> f32 {
    let dry = smoothstep(WATER_KEPT, WATER_KEPT + 36.0, reach);
    let mut add = 0.0;
    // The rim, falling away toward the coast.
    let [half_x, half_z] = HALF_EXTENT;
    let edge = (half_x - at[0].abs()).min(half_z - at[1].abs());
    if edge < RIM_WIDTH && dry > 0.0 {
        let swell = 0.7
            + 0.3 * value_noise(at[0] / 140.0, at[1] / 140.0, 0x7249)
            + 0.2 * value_noise(at[0] / 45.0, at[1] / 45.0, 0x724a);
        let toward_sea = 1.0 - smoothstep(640.0, 860.0, at[0]);
        add += RIM_RISE * (1.0 - smoothstep(0.0, RIM_WIDTH, edge)) * swell * toward_sea * dry;
    }
    // The valley's terraces and floor.
    let valley = &AREAS[3];
    if let AreaShape::Bowl(depth) = valley.shape {
        let weight = valley.weight(at);
        if weight > 0.0 {
            let steps = weight * TERRACES;
            let riser = ((steps - steps.floor() - (1.0 - RISER)) / RISER).clamp(0.0, 1.0);
            let stair = (steps.floor() + riser) / TERRACES;
            let swell = 0.5
                + 0.5 * value_noise(at[0] / 38.0, at[1] / 38.0, 0x7666)
                + 0.25 * value_noise(at[0] / 13.0, at[1] / 13.0, 0x7667);
            let floor = smoothstep(0.8, 1.0, weight);
            add += (-depth * (stair - weight) + FLOOR_SWELL * swell.clamp(0.0, 1.0) * floor) * dry;
        }
    }
    // The coast's points.
    for point in &POINTS {
        if at[0] <= point.from || at[0] >= point.to {
            continue;
        }
        let ridge = point.z + POINT_WANDER * value_noise(at[0] / 60.0, 0.5, point.salt);
        let across = (at[1] - ridge).abs() / point.half_width;
        if across >= 1.0 {
            continue;
        }
        let u = (at[0] - point.from) / (point.to - point.from);
        let along = smoothstep(0.0, 0.3, u) * (1.0 - smoothstep(0.6, 1.0, u));
        let rough = 0.8 + 0.2 * value_noise(at[0] / 14.0, at[1] / 14.0, point.salt ^ 0x55);
        let s = 1.0 - across * across;
        add += point.rise * along * s * s * rough;
    }
    add
}

/// How far from the water the shaping keeps clear of its beds and banks, in metres.
const WATER_KEPT: f32 = 4.0;

/// What the falls' cliff adds to the land at `at` (`shaped`): within its reach, the land as it would stand were
/// the river's surface the upper reach's on its shelf and the lower's below it, stepping between them at the
/// cliff, with the pool sunk at its foot; nothing past its reach.
fn cliff(at: [f32; 2], ground: f32, reach: f32, original: f32) -> f32 {
    let Cliff { lip, along, west, east, fade, pool, pool_radius, pool_depth } = CLIFF;
    let (dx, dz) = (at[0] - lip[0], at[1] - lip[1]);
    let s = dx * along[0] + dz * along[1];
    // East of the river is positive: `along` turned a quarter toward +X.
    let t = dx * along[1] - dz * along[0];
    let side = if t < 0.0 {
        1.0 - smoothstep(west, west + fade, -t)
    } else {
        1.0 - smoothstep(east, east + fade, t)
    };
    let reach_along = smoothstep(-70.0, -40.0, s) * (1.0 - smoothstep(8.0, 16.0, s));
    let weight = side * reach_along;
    if weight == 0.0 {
        return 0.0;
    }
    let lower = WATER_HEIGHT;
    let upper = lower + super::FALL_DROP;
    let mut below = wet(ground, reach, lower);
    let sunk = 1.0 - smoothstep(0.0, pool_radius, distance(at, pool));
    below -= pool_depth * sunk * (1.0 - smoothstep(-1.0, 0.5, reach));
    let above = wet(ground + super::FALL_DROP, reach, upper);
    let step = cliff_step(t);
    let up = 1.0 - smoothstep(step, step + CLIFF_STEP, s);
    let target = below + (above - below) * up;
    (target - original) * weight
}

/// How far the falls' cliff wanders upstream of its step over the river, in metres, away from the river.
pub const CLIFF_WANDER: f32 = 2.0;

/// Where along the river, from the lip, the falls' cliff steps down `t` metres across it, east positive: the shelf
/// holds to this line and falls over [`CLIFF_STEP`] past it. At the lip within 6 m of the river, so the reach's bed
/// holds to the brink and the fall's lip, its sheet and its pool stand as H8b measured them, and wandering up to
/// [`CLIFF_WANDER`] upstream past 12 m, on noise across the cliff, so its face isn't a rule's straight line.
#[must_use]
pub fn cliff_step(t: f32) -> f32 {
    let wander = 0.5 + 0.5 * value_noise(t / 9.0, 0.5, 0x7c1f);
    -CLIFF_WANDER * wander * smoothstep(6.0, 12.0, t.abs())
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
    tile_with(cell, height)
}

/// As [`tile`], with [`height`] supplied by the caller so the generator can reuse the same
/// unquantized samples for its meshes, slopes and tints.
#[must_use]
pub fn tile_with(cell: CellCoord, sample: impl Fn([f32; 2]) -> f32) -> TileFile {
    let mut tile = TileFile::filled(TILE_SIDE, Control::default(), [255; 4], 0, [0, 0]);
    let [x, z] = corner(cell);
    for j in 0..TILE_SIDE {
        for i in 0..TILE_SIDE {
            let at = (j * TILE_SIDE + i) as usize;
            let place = [x + i as f32 * SPACING, z + j as f32 * SPACING];
            tile.heights[at] = quantize(sample(place));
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

    #[global_allocator]
    static GLOBAL: sapphire_core::alloc::CountingAllocator<std::alloc::System> =
        sapphire_core::alloc::CountingAllocator::new(std::alloc::System);

    #[test]
    fn sampling_the_same_bodies_keeps_their_order_without_rebuilding_them() {
        assert!(sapphire_core::alloc::is_installed());
        let bodies = water();
        for at in [[0.0, 0.0], [320.0, 320.0], [-480.0, 512.0]] {
            let expected = bodies
                .iter()
                .map(|body| body_edge(at, body))
                .reduce(|a, b| if b.0 < a.0 { b } else { a })
                .unwrap();
            assert_eq!(nearest_water(at), expected);
            let (sample, counts) = sapphire_core::alloc::count_in_scope(|| nearest_water(at));
            assert_eq!(sample, expected);
            if sapphire_core::alloc::PER_THREAD_COUNTS {
                assert_eq!(counts.allocations, 0);
            }
        }
    }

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

    /// The shaping (M6 W22) leaves the land on every path and over the probes' ground as W13a made it, to the bit:
    /// a sample every half metre along each path and its tread either side, and every metre over [`PROBED`],
    /// clearing included.
    #[test]
    fn the_paths_and_the_probed_ground_keep_their_land() {
        let mut checked = 0;
        for (name, path) in &PATHS {
            for leg in path.windows(2) {
                let (a, b) = (leg[0], leg[1]);
                let length = distance(a, b);
                let steps = (length / 0.5).ceil().max(1.0) as u32;
                let across =
                    if length > 0.0 { [(a[1] - b[1]) / length, (b[0] - a[0]) / length] } else { [0.0; 2] };
                for step in 0..=steps {
                    let t = step as f32 / steps as f32;
                    for side in [-PATH_KEPT + 0.5, 0.0, PATH_KEPT - 0.5] {
                        let at = [
                            a[0] + (b[0] - a[0]) * t + across[0] * side,
                            a[1] + (b[1] - a[1]) * t + across[1] * side,
                        ];
                        assert_eq!(height(at).to_bits(), base_height(at).to_bits(), "{name} at {at:?}");
                        checked += 1;
                    }
                }
            }
        }
        let (min, max) = PROBED;
        for z in min[1] as i32..=max[1] as i32 {
            for x in min[0] as i32..=max[0] as i32 {
                let at = [x as f32, z as f32];
                assert_eq!(height(at).to_bits(), base_height(at).to_bits(), "the probed ground at {at:?}");
            }
        }
        assert!(checked > 20_000, "{checked} samples on the paths");
    }

    /// Beside every path, the bank from its kept land up or down to the shaped land (M6 W22) is no steeper than
    /// [`BANK_GRADE`] and a little: the grade the easing adds, the shaping's own slopes (the valley's risers, the
    /// cliff, the rim's swells) aside, a sample every metre out from the tread to the bank's far side and every
    /// two metres along each path, both sides.
    #[test]
    fn every_paths_bank_is_gentle() {
        let mut checked = 0;
        let mut steepest = (0.0_f32, "", [0.0; 2]);
        for (name, path) in &PATHS {
            for leg in path.windows(2) {
                let (a, b) = (leg[0], leg[1]);
                let length = distance(a, b);
                if length == 0.0 {
                    continue;
                }
                let across = [(a[1] - b[1]) / length, (b[0] - a[0]) / length];
                let steps = (length / 2.0).ceil() as u32;
                for step in 0..=steps {
                    let t = step as f32 / steps as f32;
                    let on = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
                    for side in [-1.0, 1.0] {
                        let out = |d: f32| [on[0] + across[0] * d * side, on[1] + across[1] * d * side];
                        for d in PATH_KEPT as u32..90 {
                            let (near, far) = (out(d as f32), out(d as f32 + 1.0));
                            let rise = shaped(near, nearest_water(near).0);
                            let bank = (rise * (free(far, rise) - free(near, rise))).abs();
                            if bank > steepest.0 {
                                steepest = (bank, name, near);
                            }
                            checked += 1;
                        }
                    }
                }
            }
        }
        assert!(steepest.0 <= BANK_GRADE * 1.05, "a bank of {steepest:?}");
        assert!(checked > 500_000, "{checked} samples");
    }

    /// The falls' cliff (M6 W22): across the river and either side of it, the land a metre above the step stands
    /// 3 to 6 m over the land a metre below it (the most beside the river, over the pool), whole within the cliff's
    /// width, with the step at the fall's lip over the river and wandering upstream away from it; the pool at its
    /// foot lies deeper than the bed.
    #[test]
    fn the_falls_stand_on_a_cliff_over_their_pool() {
        let Cliff { lip, along, west, east, pool, pool_depth, .. } = CLIFF;
        let across = [along[1], -along[0]];
        let at =
            |s: f32, t: f32| [lip[0] + along[0] * s + across[0] * t, lip[1] + along[1] * s + across[1] * t];
        for t in [-west + 2.0, -8.0, -5.0, 0.0, 5.0, 10.0, 20.0, east - 2.0] {
            let step = cliff_step(t);
            assert!((-CLIFF_WANDER..=0.0).contains(&step), "the step at {step} m");
            if t.abs() <= 6.0 {
                assert_eq!(step, 0.0, "the step over the river, at the lip");
            }
            let (above, below) = (height(at(step - 1.0, t)), height(at(step + CLIFF_STEP + 1.0, t)));
            let drop = above - below;
            assert!((3.0..=6.0).contains(&drop), "the cliff drops {drop} m {t} m across");
        }
        let bed = height(at(14.0, 0.0));
        assert!(height(pool) < bed - pool_depth * 0.5, "the pool at {} m, the bed at {bed} m", height(pool));
    }

    /// The falls' reach on its bed and its sheet clear of the step (M6 Z3), on the ground as the cooks hold
    /// it: the simulation's field (the desktops' 1 m samples) and the phones' drawn tiles (every second sample).
    ///
    /// - **The reach holds its bed to the lip:** over its last 2 m, where the step once left a hollow 4 m high under
    ///   it, its water stands no deeper on the field than the bed's metre (`wet`); within the metre before the
    ///   lip, under 2.5 m, where a triangle reaches across the lip's line to a sample past it.
    /// - **No ground crosses the falling water:** the sheet leaves the lip at the river's speed there, `v`, and falls
    ///   `g x² / (2 v²)` past it, while the simulation reads its surface on the line from lip to foot; the lower of
    ///   the two (the line, over the whole run, at the nature fall's 3 m/s) stands over both cooks' ground across
    ///   the river by [`SHEET_CLEAR`], the step falling its 4 to 5 m over a sample or two where the sheet falls
    ///   0.5 m. Past the brink, the ground stands under the sheet's whole thickness too ([`FALL_SHEET`] square to
    ///   it), clear of the banks; at the brink the sheet runs over its ledge.
    #[test]
    fn the_falls_reach_stands_on_its_bed_to_the_lip_and_its_sheet_clears_the_step() {
        use sapphire_zone::terrain::halve;
        use sapphire_zone::water::FALL_SHEET;
        use sapphire_zone::water::river::stretch_falls;
        const GRAVITY: f32 = 9.81;
        /// How far over both cooks' ground the sheet's surface stands at the least, and from how far past the lip
        /// the ground stands under its whole thickness, in metres.
        const SHEET_CLEAR: f32 = 0.4;
        const BRINK: f32 = 0.3;
        let Cliff { lip, along, .. } = CLIFF;
        let across = [along[1], -along[0]];
        let at =
            |s: f32, t: f32| [lip[0] + along[0] * s + across[0] * t, lip[1] + along[1] * s + across[1] * t];
        let points = water()
            .into_iter()
            .find_map(|body| match body.shape {
                WaterShape::River { points } => Some(points),
                _ => None,
            })
            .expect("the river");
        let fall =
            (0..points.len() - 1).find(|&k| stretch_falls(points[k].at, points[k + 1].at)).expect("a fall");
        let (top, foot) = (points[fall], points[fall + 1]);
        assert_eq!([top.at[0], top.at[2]], lip, "the cliff's lip is the fall's");
        let run = (foot.at[0] - top.at[0]).hypot(foot.at[2] - top.at[2]);
        // The cliff's way is the line's in plan, and the river is narrow enough that the step holds at the lip all
        // across it and a metre past either bank (`cliff_step` is 0 within 6 m of the river).
        let way = [(foot.at[0] - top.at[0]) / run, (foot.at[2] - top.at[2]) / run];
        assert!(
            (way[0] - along[0]).hypot(way[1] - along[1]) < 1e-3,
            "the cliff's way {along:?}, the line's {way:?}"
        );
        let half = top.width / 2.0;
        assert!(half + 1.0 <= 6.0, "a river {} m wide at the lip", top.width);
        let drop = top.at[1] - foot.at[1];
        let reach = FALL_SHEET * run.hypot(drop) / run;
        let line = |s: f32| top.at[1] - drop * s / run;
        let arc = |s: f32| top.at[1] - GRAVITY * s * s / (2.0 * top.speed * top.speed);
        let desktop = terrain_field();
        let cell =
            CellCoord { x: (lip[0] / CELL_SIZE).floor() as i32, z: (lip[1] / CELL_SIZE).floor() as i32 };
        let mut phones =
            CookedTerrainField::of_tiles(TILE_SIDE / 2 + 1, HEIGHTS, [(cell, &halve(&tile(cell)))]);
        phones.spacing = 2.0 * SPACING;
        let (mut deepest, mut clear, mut under) = ([0.0f32; 2], f32::MAX, f32::MAX);
        let steps = (half * 10.0).round() as i32;
        for k in -steps..=steps {
            let t = k as f32 * 0.1;
            for m in -300..=300 {
                let s = m as f32 * 0.01;
                let [x, z] = at(s, t);
                let ground = desktop.height_at(x, z).expect("the field");
                if (-2.0..=0.0).contains(&s) {
                    let band = usize::from(s > -1.0);
                    deepest[band] = deepest[band].max(top.at[1] - ground);
                }
                if s > 0.0 && s <= run {
                    let sheet = line(s).min(arc(s));
                    let drawn = phones.height_at(x, z).expect("the phones' tile");
                    clear = clear.min(sheet - ground).min(sheet - drawn);
                    if s >= BRINK && t.abs() <= half - 0.5 {
                        under = under.min(sheet - reach - ground);
                    }
                }
            }
        }
        assert!(deepest[0] <= 1.0 && deepest[1] <= 2.5, "the reach's water over its bed: {deepest:?} m");
        assert!(clear >= SHEET_CLEAR, "the sheet over the ground by {clear} m");
        assert!(under >= 0.25, "past the brink, the sheet's underside over the ground by {under} m");
        // The arc at the lip's speed stands over the line over the whole run, so the line is the sheet that binds.
        assert!((1..=100).all(|k| arc(run * k as f32 / 100.0) >= line(run * k as f32 / 100.0)));
    }

    /// The rim (M6 W22) stands the zone's edge higher than the land inside it, but toward the coast's sea and
    /// where the river leaves the zone; the coast's points rise over the sea and sink under it by the edge.
    #[test]
    fn the_rim_stands_at_the_edge_and_the_points_run_into_the_sea() {
        let [half_x, half_z] = HALF_EXTENT;
        let mut raised = 0;
        let edge: Vec<[f32; 2]> = (0..64)
            .map(|k| -half_x + 16.0 + k as f32 * 28.0)
            .flat_map(|x| [[x, -half_z + 2.0], [x, half_z - 2.0]])
            .filter(|at| at[0] < 500.0)
            .collect();
        for &at in &edge {
            let lift = height(at) - base_height(at);
            if lift > 6.0 {
                raised += 1;
            }
        }
        assert!(raised * 10 > edge.len() * 7, "{raised} of {} edge samples raised", edge.len());
        // The river's gap at the north edge.
        assert_eq!(height([180.0, -638.0]).to_bits(), base_height([180.0, -638.0]).to_bits());
        for point in &POINTS {
            let crest = (point.from as i32..point.to as i32)
                .map(|x| height([x as f32, point.z]))
                .fold(f32::MIN, f32::max);
            assert!(crest > super::super::SEA_HEIGHT + 8.0, "a point's crest at {crest} m");
            assert!(height([1020.0, point.z]) < super::super::SEA_HEIGHT, "a point at the edge");
        }
    }

    /// The valley (M6 W22) steps down to its floor in terraces: along a line from its rim to its middle, the land
    /// falls in risers steeper than the slope rule's 28 degrees between flatter treads, and its floor is no longer
    /// one level.
    #[test]
    fn the_valley_steps_down_in_terraces() {
        let valley = &AREAS[3];
        let middle = valley.middle();
        let (mut steep, mut flat) = (0, 0);
        let mut previous = height([middle[0] + 158.0, middle[1] + 30.0]);
        for k in 1..100 {
            let at = [middle[0] + 158.0 - k as f32, middle[1] + 30.0];
            let here = height(at);
            let slope = (previous - here).abs();
            if slope > 0.55 {
                steep += 1;
            } else if slope < 0.2 {
                flat += 1;
            }
            previous = here;
        }
        assert!(steep >= 3 && flat >= 30, "{steep} steep metres, {flat} flat");
        let floor: Vec<f32> =
            (0..9).map(|k| height([middle[0] - 40.0 + 10.0 * k as f32, middle[1] - 20.0])).collect();
        let (low, high) =
            floor.iter().fold((f32::MAX, f32::MIN), |(low, high), &h| (low.min(h), high.max(h)));
        assert!(high - low > 0.8, "the floor from {low} to {high} m");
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
