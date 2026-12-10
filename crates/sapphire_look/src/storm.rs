//! The storm's sky as a frame draws it (M6 Y4): the weather's storm deck, resolved for the camera, with the
//! storm cells on the horizon and the lightning's flashes that light them.
//!
//! - **The deck** ([`StormDeck`], the weather's `sky` group) is a low lid of cloud the sky paints overhead:
//!   its cover, base, darkness and its drift along the wind ([`StormSky::drift`], metres a second).
//! - **The cells** ([`StormCell`]) are distant thunderheads on the horizon, flat towers with a glowing core,
//!   placed by a hash of the zone's seed and the hour ([`storm_cells`]): the same hour of the same zone shows
//!   the same cells on every machine. Each hour's set rises in over its first [`CELL_RISE`] hours and sinks
//!   over its last, so the horizon never cuts from one set to the next. They grow with the deck's cover.
//! - **The flashes** ([`StormSky::light`]): the lightning's strikes still flashing (where each fell and its
//!   weight), read from the world's lightning, never stepped. The brightest lights the deck from within over
//!   where it fell; each lights the cells whose bearing it falls near.
//!
//! The default draws no deck and no cells: a frame without a storm draws through the sky's plain variants.

use glam::{Vec2, Vec3};
use sapphire_math::det;

use crate::StormDeck;

/// The most storm cells a frame carries; a tier draws as many as its sky's settings say.
pub const MAX_STORM_CELLS: usize = 4;
/// The share of an hour each hour's cells take to rise over the horizon, and to sink at its end.
pub const CELL_RISE: f32 = 0.1;
/// How fast the deck drifts for a drift of 1 in a wind of strength 1, in metres a second.
pub const DECK_DRIFT_SPEED: f32 = 5.0;
/// How far either side of a cell's middle a strike's bearing lights it, in its half widths.
pub const CELL_FLASH_REACH: f32 = 3.0;
/// A cell's core glows this much with no strike near it: a storm's distant, steady flicker of light.
pub const CELL_STEADY_GLOW: (f32, f32) = (0.08, 0.25);

const TAU: f32 = std::f32::consts::TAU;

/// One storm cell on the horizon (see the [module docs](self)). A height of 0 draws nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StormCell {
    /// Its bearing, in radians from 0 to τ, as the sky measures it: `atan2(x, -z)` of a direction, so 0 is
    /// −Z and τ/4 is +X.
    pub azimuth: f32,
    /// Half its tower's width, in radians of azimuth.
    pub half_width: f32,
    /// How high its top stands, as a direction's height (about radians of elevation).
    pub height: f32,
    /// How bright its core glows, 0 to about 1: its steady light and the flashes near it.
    pub glow: f32,
}

/// The storm's sky for one frame (see the [module docs](self)). The default is no storm.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StormSky {
    /// The deck: a cover of 0 draws neither it nor the cells.
    pub deck: StormDeck,
    /// Its drift over the ground, metres a second along X and Z.
    pub drift: Vec2,
    /// Toward the brightest flash under the deck, from the camera to the deck over where it fell, its base
    /// over the world's origin (unit, or zero with none).
    pub flash_toward: Vec3,
    /// That flash's weight, 0 to the lightning's peak (0.7): 0 with none.
    pub flash: f32,
    pub cells: [StormCell; MAX_STORM_CELLS],
}

impl StormSky {
    /// The storm sky of `deck` in a zone seeded `seed` at `hours` of the day, drifting with `wind` (the wind
    /// field's global direction times its strength), with no flash yet ([`Self::light`]). No cover, no storm.
    #[must_use]
    pub fn new(deck: StormDeck, seed: u64, hours: f32, wind: Vec3) -> Self {
        let cover = if deck.cover.is_finite() { deck.cover.clamp(0.0, 1.0) } else { 0.0 };
        if cover <= 0.0 {
            return Self::default();
        }
        let flat = Vec2::new(wind.x, wind.z);
        let drift =
            if flat.is_finite() { flat * (deck.drift.max(0.0) * DECK_DRIFT_SPEED) } else { Vec2::ZERO };
        let mut cells = storm_cells(seed, hours);
        for cell in &mut cells {
            cell.height *= cover;
            cell.glow *= cover;
        }
        Self { deck: StormDeck { cover, ..deck }, drift, cells, ..Self::default() }
    }

    /// Lights it with the lightning's `flashes` (where each strike still flashing fell and its weight) seen from
    /// `camera`: the brightest under the deck, and each near the cells its bearing falls by.
    pub fn light(&mut self, camera: Vec3, flashes: impl Iterator<Item = (Vec3, f32)>) {
        if self.deck.cover <= 0.0 {
            return;
        }
        for (place, weight) in flashes {
            let offset = place - camera;
            if !(weight > 0.0 && offset.is_finite()) {
                continue;
            }
            if weight > self.flash {
                // The deck's base is over the world's origin, so over the camera less its height (M6 V12),
                // and at least 100 m over it as the sky paints it (render's `storm::over_camera`; the 100 m is
                // its `BASE.0` and tod's `DECK_BASE.0`, which look can't reach).
                let over = (self.deck.base - camera.y).max(100.0);
                let toward = Vec3::new(offset.x, over, offset.z).normalize_or_zero();
                (self.flash, self.flash_toward) = (weight, toward);
            }
            let bearing = azimuth(offset);
            for cell in self.cells.iter_mut().filter(|cell| cell.height > 0.0) {
                let apart = (bearing - cell.azimuth + TAU * 1.5).rem_euclid(TAU) - TAU * 0.5;
                let near = 1.0 - apart.abs() / (CELL_FLASH_REACH * cell.half_width);
                if near > 0.0 {
                    cell.glow += weight * near * self.deck.cover;
                }
            }
        }
    }

    /// How many of its cells draw: those standing over the horizon.
    #[must_use]
    pub fn cells_drawn(&self, most: usize) -> usize {
        self.cells.iter().take(most).filter(|cell| cell.height > 0.0).count()
    }
}

/// `offset`'s bearing as the sky measures it (see [`StormCell::azimuth`]), 0 to τ.
fn azimuth(offset: Vec3) -> f32 {
    if offset.x == 0.0 && offset.z == 0.0 {
        return 0.0;
    }
    det::atan2(offset.x, -offset.z).rem_euclid(TAU)
}

/// The cells of the hour `hours` falls in, for a zone seeded `seed` (see the [module docs](self)): risen in
/// over the hour's first [`CELL_RISE`], sunk over its last. Integer hashing and IEEE arithmetic alone.
#[must_use]
pub fn storm_cells(seed: u64, hours: f32) -> [StormCell; MAX_STORM_CELLS] {
    let hours = if hours.is_finite() { hours.rem_euclid(24.0) } else { 0.0 };
    let hour = hours.floor();
    let into = hours - hour;
    let risen = (into / CELL_RISE).min((1.0 - into) / CELL_RISE).clamp(0.0, 1.0);
    let risen = risen * risen * (3.0 - 2.0 * risen);
    let mut state = seed ^ (hour as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    // A unit share from the hash's top 24 bits.
    let mut share = || (split_mix(&mut state) >> 40) as f32 / (1u64 << 24) as f32;
    // Spread about the horizon: each cell in its own quarter, placed within it.
    let turn = share();
    std::array::from_fn(|index| {
        let azimuth = ((index as f32 + 0.15 + 0.7 * share()) / MAX_STORM_CELLS as f32 + turn) * TAU;
        StormCell {
            azimuth: azimuth.rem_euclid(TAU),
            half_width: 0.035 + 0.05 * share(),
            height: (0.06 + 0.08 * share()) * risen,
            glow: CELL_STEADY_GLOW.0 + (CELL_STEADY_GLOW.1 - CELL_STEADY_GLOW.0) * share(),
        }
    })
}

/// SplitMix64's step: the next of a well-mixed sequence.
fn split_mix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn storm() -> StormDeck {
        StormDeck { cover: 1.0, base: 650.0, darkness: 0.55, drift: 1.2 }
    }

    /// The cells are a function of the seed and the hour: the same twice, another hour or zone another set,
    /// rising in and sinking out at the hour's ends without a cut, spread around the horizon.
    #[test]
    fn cells_are_the_zones_and_the_hours() {
        let noon = storm_cells(7, 12.5);
        assert_eq!(noon, storm_cells(7, 12.5));
        assert_ne!(noon, storm_cells(8, 12.5), "another zone");
        assert_ne!(noon, storm_cells(7, 13.5), "another hour");
        assert!(noon.iter().all(|cell| cell.height > 0.05 && (0.0..TAU).contains(&cell.azimuth)));
        let mut bearings: Vec<f32> = noon.iter().map(|cell| cell.azimuth).collect();
        bearings.sort_by(f32::total_cmp);
        for pair in bearings.windows(2) {
            assert!(pair[1] - pair[0] > 0.3 * TAU / MAX_STORM_CELLS as f32, "spread: {bearings:?}");
        }
        assert!(storm_cells(7, 13.0).iter().all(|cell| cell.height == 0.0), "sunk at the hour's turn");
        let rising = storm_cells(7, 13.0 + CELL_RISE * 0.5);
        let risen = storm_cells(7, 13.0 + CELL_RISE);
        for (rising, risen) in rising.iter().zip(&risen) {
            assert!(rising.height > 0.0 && rising.height < risen.height && rising.azimuth == risen.azimuth);
        }
        assert_eq!(storm_cells(7, 37.5), storm_cells(7, 13.5), "hours wrap at midnight");
    }

    /// No cover, no storm; the cells grow with the cover; the deck drifts along the wind.
    #[test]
    fn a_storm_grows_with_its_cover_and_drifts_with_the_wind() {
        let wind = Vec3::new(2.0, 0.0, 0.0);
        assert_eq!(StormSky::new(StormDeck::NONE, 7, 12.5, wind), StormSky::default());
        let full = StormSky::new(storm(), 7, 12.5, wind);
        let half = StormSky::new(StormDeck { cover: 0.5, ..storm() }, 7, 12.5, wind);
        assert_eq!(full.drift, Vec2::new(2.0 * 1.2 * DECK_DRIFT_SPEED, 0.0));
        for (full, half) in full.cells.iter().zip(&half.cells) {
            assert!((half.height - full.height * 0.5).abs() < 1e-6);
        }
        let wild = StormSky::new(StormDeck { cover: f32::NAN, ..storm() }, 7, 12.5, wind);
        assert_eq!(wild, StormSky::default(), "a cover that isn't finite is none");
        assert_eq!(full.cells_drawn(4), 4);
        assert_eq!(full.cells_drawn(2), 2);
    }

    /// The brightest flash lights the deck over where it fell; a strike lights the cells its bearing falls
    /// near, and no other.
    #[test]
    fn flashes_light_the_deck_over_them_and_the_cells_near_them() {
        let mut sky = StormSky::new(storm(), 7, 12.5, Vec3::ZERO);
        let camera = Vec3::new(10.0, 5.0, -3.0);
        let cell = sky.cells[1];
        let (sin, cos) = (cell.azimuth.sin(), cell.azimuth.cos());
        // Under the cell's middle, 900 m out, and a dimmer one opposite.
        let under = camera + Vec3::new(sin * 900.0, -20.0, -cos * 900.0);
        let opposite = camera - Vec3::new(sin * 900.0, 0.0, -cos * 900.0);
        let before = sky.cells;
        sky.light(camera, [(opposite, 0.2), (under, 0.5)].into_iter());
        assert_eq!(sky.flash, 0.5);
        let toward = sky.flash_toward;
        assert!(
            toward.y > 0.0 && (toward.x * cos + toward.z * sin).abs() < 1e-3,
            "over the strike: {toward}"
        );
        // Aimed at the deck's base over the world's origin, 650 m, so 645 m over the camera 900 m out (M6 V12).
        let elevation = toward.y.atan2(Vec2::new(toward.x, toward.z).length());
        assert!((elevation - 645.0f32.atan2(900.0)).abs() < 1e-4, "the aim's height: {elevation}");
        // A camera within 100 m of the base sees the deck held 100 m over it, as the sky paints it.
        let mut high = StormSky::new(storm(), 7, 12.5, Vec3::ZERO);
        high.light(Vec3::new(0.0, 600.0, 0.0), [(Vec3::new(900.0, 0.0, 0.0), 0.5)].into_iter());
        assert!((high.flash_toward.y.atan2(high.flash_toward.x) - 100.0f32.atan2(900.0)).abs() < 1e-4);
        assert!((sky.cells[1].glow - before[1].glow - 0.5).abs() < 1e-3, "the cell it fell under");
        let lit = sky.cells.iter().zip(&before).filter(|(now, was)| now.glow > was.glow).count();
        assert!(lit <= 2, "only the cells by the strikes' bearings: {:?}", sky.cells);
        let mut calm = StormSky::default();
        calm.light(camera, [(under, 0.5)].into_iter());
        assert_eq!(calm, StormSky::default(), "no deck, nothing lit");
    }
}
