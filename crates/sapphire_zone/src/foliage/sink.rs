//! How far a tree's impostor card sinks (M6 W16d): a byte the scatter cooker writes into each tree's instance
//! ([`ScatterInstance::sink`](super::ScatterInstance::sink)), which the renderer's impostor draw reads.
//!
//! Past its finest level the drawn terrain is a coarser level's: its vertices a grid of `spacing · 2^level` apart,
//! morphing toward the next, so on a convex rise it lies below the height field a tree stands on, and the tree's
//! card, standing on the field's height, floats by the difference. Where the error is the drawn ground's under the
//! card's root, sinking the card by it never raises a card and never sinks one more than the ground's error
//! there allows. The renderer knows the grid its distance draws at ([`sink_metres`]'s `grid`); the cook knows each
//! tree's own error at every grid a tier draws ([`GRIDS`]), and one byte carries a bound of it:
//!
//! - **What:** a level's surface at grid `g` is the field's samples every `g` metres from the terrain's −X −Z
//!   corner (the far edge's samples held at the edge, as a vertex past it stands), each square cut on its −X −Z to
//!   +X +Z diagonal, as the renderer's levels cut it. The level of half that grid morphs into it, each vertex odd
//!   on its grid sliding to its −X or −Z neighbour, and a morphing surface needn't stand between the two levels',
//!   so the error at `g` is the field's height at a root over the lowest of the morph's surfaces there, at every
//!   sixteenth of the way (the coarser level's the last), or nothing where they all stand higher.
//! - **The bound:** the worst error over every grid, `most`, and the largest `knee` (a power of two from 2 to
//!   256 m) for which the error at each grid `g` is at most `most · min(1, g / knee)`. A ridge's error grows with
//!   the grid, so its knee is late and a card near the eye, over a fine level, sinks a little; a cliff's edge is
//!   wrong by its drop at every grid past its width, so its knee is early. A tree on flat ground, or at the lowest
//!   sample of its square in a hollow, is never sunk; on a hollow's side the morph's spread can sink it a little
//!   (by up to 0.18 of the square's worst sample off a half-grid triangle's plane, `2 · MORPH_SPREAD`).
//! - **The byte:** `most` in bits 0 to 4 as `16 · (c / 31)²` metres, rounded up (0 is no sink, 31 holds 16 m and
//!   saturates there), the knee's power in bits 5 to 7. Only the cook's `f32` `sqrt` and `+ − × ÷`: the same byte on
//!   every machine.
//!
//! A tree on a collider over the terrain (a rock, a bridge), and a tree over a hole, takes no sink: what it
//! stands on is drawn whole.

use crate::terrain::CookedTerrainField;

/// The grids, in metres, any tier's levels draw a far tree's ground at: the desktops' 1 m levels from their
/// second (2 m) to their seventh (64 m), and the phones' 2 m levels from their first to their sixth (2 to 64 m).
pub const GRIDS: [f32; 6] = [2.0, 4.0, 8.0, 16.0, 32.0, 64.0];

/// The most a level's morph share differs between two vertices of one of its triangles, on every tier: a vertex's
/// share runs from 0 to 1 over the last `morph` of the level's range of `near · patch` grid steps, so two vertices
/// a diagonal (√2 steps) apart differ by at most `√2 / (morph · near · patch)`; the tiers' 0.2 of 5 patches of 16
/// give `√2 / 16` (the renderer's tests hold every tier to it).
pub const MORPH_SPREAD: f32 = std::f32::consts::SQRT_2 / 16.0;

/// The most a byte holds, in metres: past it a sink saturates.
pub const MOST: f32 = 16.0;

/// Steps of the byte's `most`: bits 0 to 4.
const STEPS: u8 = 31;

/// `byte`'s sink, in metres, for a tree whose ground draws at a grid of `grid` metres: `most · min(1, grid /
/// knee)`. `foliage.wgsl`'s `impostor_sink` is the renderer's copy.
#[must_use]
pub fn sink_metres(byte: u8, grid: f32) -> f32 {
    let step = f32::from(byte & STEPS) / f32::from(STEPS);
    let knee = f32::from(2u16 << (byte >> 5));
    MOST * step * step * (grid / knee).min(1.0)
}

/// The sink of every tree standing on a zone's terrain field ([`Self::byte`]).
pub struct TerrainSink<'a> {
    field: &'a CookedTerrainField,
    /// The levels' morph spread ([`MORPH_SPREAD`]).
    spread: f32,
    /// The terrain's −X −Z corner and its far corner, in metres.
    low: [f32; 2],
    high: [f32; 2],
}

impl<'a> TerrainSink<'a> {
    /// The sinks over `field`, drawn by the tiers' levels ([`MORPH_SPREAD`]); `None` for a field without cells.
    #[must_use]
    pub fn new(field: &'a CookedTerrainField) -> Option<Self> {
        Self::with_spread(field, MORPH_SPREAD)
    }

    /// The sinks over `field` drawn by levels whose morph shares differ by at most `spread` across a triangle.
    #[must_use]
    pub fn with_spread(field: &'a CookedTerrainField, spread: f32) -> Option<Self> {
        let (low, high) = field.bounds()?;
        Some(Self { field, spread, low, high })
    }

    /// The byte of a tree rooted at `root`: 0 where it doesn't stand on the field (over a hole, off it, or on
    /// something higher), else its errors' bound (see the [module docs](self)).
    #[must_use]
    pub fn byte(&self, root: [f32; 3]) -> u8 {
        self.bound(root).0
    }

    /// [`Self::byte`], and the worst error it bounds in metres (0 where the byte is 0): past [`MOST`] the byte
    /// saturates and the card sinks [`MOST`] alone, which the scatter cooker warns of.
    #[must_use]
    pub fn bound(&self, root: [f32; 3]) -> (u8, f32) {
        let [x, y, z] = root;
        let Some(height) = self.field.height_at(x, z) else { return (0, 0.0) };
        if y > height {
            return (0, 0.0);
        }
        let mut errors = [0.0f32; GRIDS.len()];
        for (error, &grid) in errors.iter_mut().zip(&GRIDS) {
            if let Some(lowest) = self.lowest_morph(x, z, grid) {
                *error = (height - lowest).max(0.0);
            }
        }
        let most = errors.iter().fold(0.0f32, |most, &error| most.max(error));
        if most <= 0.0 {
            return (0, 0.0);
        }
        // The least step whose metres hold `most`: the root's estimate, then up while the decode falls short.
        let mut step = ((most / MOST).sqrt() * f32::from(STEPS)).ceil().clamp(1.0, f32::from(STEPS)) as u8;
        while step < STEPS && sink_metres(step, f32::INFINITY) < most {
            step += 1;
        }
        // The latest knee under which every grid's error holds.
        let byte = (0..8u8)
            .rev()
            .map(|knee| step | knee << 5)
            .find(|&byte| errors.iter().zip(&GRIDS).all(|(&error, &grid)| error <= sink_metres(byte, grid)))
            .unwrap_or(step);
        (byte, most)
    }

    /// The lowest the drawn ground stands at `(x, z)` as the level whose vertices stand half `grid` apart morphs
    /// into the level of `grid` (each of [`MORPH_STEPS`]' shares of the way, the last the coarser level itself),
    /// if the square of `grid` there stands over ground at all nine of its half-grid samples. Its vertices' shares
    /// differ by up to the spread, which moves the ground from a morph of one share by at most the spread times
    /// how far a slid vertex runs off its triangles' planes; twice the square's worst sample off a half-grid
    /// triangle's plane bounds that, and the lowest stands that much lower, though never under the square's
    /// least sample, since every morph's height is a blend of its samples'. Flat ground and a plane slope have
    /// none: there every morph is the ground itself.
    fn lowest_morph(&self, x: f32, z: f32, grid: f32) -> Option<f32> {
        let corner = |along: f32, axis: usize| {
            let low = self.low[axis];
            low + ((along - low) / grid).floor() * grid
        };
        let (x0, z0) = (corner(x, 0), corner(z, 1));
        let half = grid / 2.0;
        // A vertex past the far edge stands on it: just inside, where the field holds the edge's samples.
        let held = |at: f32, axis: usize| at.min(self.high[axis].next_down());
        let mut heights = [[0.0f32; 3]; 3];
        for (j, row) in heights.iter_mut().enumerate() {
            for (i, height) in row.iter_mut().enumerate() {
                let (at_x, at_z) = (x0 + i as f32 * half, z0 + j as f32 * half);
                *height = self.field.height_at(held(at_x, 0), held(at_z, 1))?;
            }
        }
        let (u, v) = ((x - x0) / half, (z - z0) / half);
        let lowest = (0..=MORPH_STEPS)
            .map(|step| morphed(&heights, u, v, step as f32 / MORPH_STEPS as f32))
            .fold(f32::INFINITY, f32::min);
        // Every morph's height is a blend of the nine samples': never under the least of them.
        let least = heights.iter().flatten().fold(f32::INFINITY, |least, &height| least.min(height));
        Some((lowest - 2.0 * self.spread * off_plane(&heights)).max(least))
    }
}

/// The shares of a morph [`TerrainSink::byte`] takes the drawn ground's height at: 0, a sixteenth, …, the whole.
const MORPH_STEPS: u32 = 16;

/// How far the farthest of a square's nine half-grid samples `heights` (`[j][i]`) stands off the plane of any of
/// its eight half-grid triangles.
fn off_plane(heights: &[[f32; 3]; 3]) -> f32 {
    let mut worst = 0.0f32;
    for (j, i) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
        for triangle in [[[0, 0], [0, 1], [1, 1]], [[0, 0], [1, 1], [1, 0]]] {
            let [a, b, c] =
                triangle.map(|[di, dj]| [(i + di) as f32, (j + dj) as f32, heights[j + dj][i + di]]);
            // The plane through the three: height = a + du · (u − a.u) + dv · (v − a.v).
            let det = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
            let du = ((b[2] - a[2]) * (c[1] - a[1]) - (c[2] - a[2]) * (b[1] - a[1])) / det;
            let dv = ((b[0] - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (b[2] - a[2])) / det;
            for (sj, row) in heights.iter().enumerate() {
                for (si, &height) in row.iter().enumerate() {
                    let plane = a[2] + du * (si as f32 - a[0]) + dv * (sj as f32 - a[1]);
                    worst = worst.max((height - plane).abs());
                }
            }
        }
    }
    worst
}

/// The height at `(u, v)`, in half-grid steps from a square's −X −Z corner (both in 0 to 2), of the square's
/// half-grid mesh `heights` (`[j][i]`) morphed `share` of the way to the square's own two triangles, as the
/// renderer's vertex stage morphs a level: each vertex odd along an axis slides that share of the way to its −X
/// or −Z neighbour, its height with it, and each half-grid square is cut on its −X −Z to +X +Z diagonal
/// (`terrain::SQUARE_TRIANGLES`). At the whole share, the coarser level.
fn morphed(heights: &[[f32; 3]; 3], u: f32, v: f32, share: f32) -> f32 {
    if share >= 1.0 {
        // The square's own two triangles, by the same diagonal.
        let (u, v) = (u / 2.0, v / 2.0);
        let [h00, h10, h01, h11] = [heights[0][0], heights[0][2], heights[2][0], heights[2][2]];
        return if u >= v {
            h00 + u * (h10 - h00) + v * (h11 - h10)
        } else {
            h00 + v * (h01 - h00) + u * (h11 - h01)
        };
    }
    let vertex = |i: usize, j: usize| {
        let (to_i, to_j) = (i - i % 2, j - j % 2);
        let lerp = |a: f32, b: f32| a * (1.0 - share) + b * share;
        [lerp(i as f32, to_i as f32), lerp(j as f32, to_j as f32), lerp(heights[j][i], heights[to_j][to_i])]
    };
    let mut nearest = (f32::INFINITY, heights[0][0]);
    for (j, i) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
        for triangle in [[[0, 0], [0, 1], [1, 1]], [[0, 0], [1, 1], [1, 0]]] {
            let [a, b, c] = triangle.map(|[di, dj]| vertex(i + di, j + dj));
            let area = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
            if area.abs() <= 1e-9 {
                continue;
            }
            let wa = ((b[0] - u) * (c[1] - v) - (c[0] - u) * (b[1] - v)) / area;
            let wb = ((c[0] - u) * (a[1] - v) - (a[0] - u) * (c[1] - v)) / area;
            let wc = 1.0 - wa - wb;
            let height = wa * a[2] + wb * b[2] + wc * c[2];
            // Inside, or nearest to inside where the point falls on a seam by rounding.
            let outside = (-wa).max(-wb).max(-wc);
            if outside <= 0.0 {
                return height;
            }
            if outside < nearest.0 {
                nearest = (outside, height);
            }
        }
    }
    nearest.1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terrain::CookedFieldCell;

    /// Two by two cells of 64 m at 1 m from (−1, −1), its heights `height(x, z)` metres in 0 to 64.
    fn field(height: impl Fn(f32, f32) -> f32) -> CookedTerrainField {
        let side = 65u32;
        let cells = [[-1, -1], [-1, 0], [0, -1], [0, 0]]
            .into_iter()
            .map(|coord: [i32; 2]| {
                let samples = (0..side as i32).flat_map(|j| (0..side as i32).map(move |i| (i, j)));
                let heights = samples
                    .map(|(i, j)| {
                        let (x, z) = ((coord[0] * 64 + i) as f32, (coord[1] * 64 + j) as f32);
                        (height(x, z) / 64.0 * 65535.0).round() as u16
                    })
                    .collect();
                CookedFieldCell { coord, heights, holes: vec![0; (64 * 64usize).div_ceil(32)] }
            })
            .collect();
        CookedTerrainField { spacing: 1.0, side, height_min: 0.0, height_max: 64.0, cells }
    }

    /// The field's height at `(x, z)` over the lowest the ground of `grid` there stands, morph and all, as the
    /// module docs define it.
    fn error(sink: &TerrainSink<'_>, x: f32, z: f32, grid: f32) -> f32 {
        sink.field.height_at(x, z).unwrap() - sink.lowest_morph(x, z, grid).unwrap()
    }

    #[test]
    fn a_byte_decodes_to_its_most_and_knee_and_grows_with_the_grid() {
        assert_eq!(sink_metres(0, 64.0), 0.0);
        assert_eq!(sink_metres(31, 2.0), MOST);
        // Knee 2^(k + 1) m: half the most at half the knee, the most from it on.
        let byte = 31 | 3 << 5;
        assert_eq!(sink_metres(byte, 8.0), MOST * 0.5);
        assert_eq!(sink_metres(byte, 16.0), MOST);
        assert_eq!(sink_metres(byte, 1000.0), MOST);
        for byte in 0..=255u8 {
            let sinks: Vec<f32> = GRIDS.iter().map(|&grid| sink_metres(byte, grid)).collect();
            assert!(sinks.windows(2).all(|pair| pair[0] <= pair[1]), "{byte}");
        }
    }

    /// A ridge's crest takes a byte that holds its error at every grid, and sinks more on a coarser one; flat
    /// ground, a hollow, a root over the field (on a rock) and a root off it take none.
    #[test]
    fn a_tree_on_a_ridge_sinks_by_a_bound_of_its_errors_and_one_on_flat_ground_or_a_rock_by_none() {
        // A ridge along z = 13 rising 6 m over 20 m either side, on flat ground at 10 m, and a hollow at x = −40.
        let field = field(|x, z| {
            let (across, from) = ((z - 13.0) / 20.0, (x + 40.0) / 10.0);
            let ridge = (1.0 - across * across).max(0.0) * 6.0;
            let hollow = -(1.0 - from * from).max(0.0) * 3.0;
            10.0 + ridge + hollow
        });
        let sink = TerrainSink::new(&field).expect("cells");
        let root = |x: f32, z: f32| [x, field.height_at(x, z).unwrap(), z];
        let crest = sink.byte(root(5.3, 13.0));
        assert_ne!(crest, 0);
        for &grid in &GRIDS {
            let error = error(&sink, 5.3, 13.0, grid);
            assert!(error <= sink_metres(crest, grid), "{grid} m: {error} over {}", sink_metres(crest, grid));
        }
        assert!(sink_metres(crest, 4.0) < sink_metres(crest, 64.0));
        // Flat ground: every level stands where the field does.
        assert_eq!(sink.byte(root(30.0, -40.0)), 0);
        // In the hollow, at its lowest sample, every level and morph stands at or over the field.
        assert_eq!(sink.byte(root(-40.0, -40.0)), 0);
        // On a rock 2 m over the crest, and off the terrain.
        let [x, y, z] = root(5.3, 13.0);
        assert_eq!(sink.byte([x, y + 2.0, z]), 0);
        assert_eq!(sink.byte([500.0, 10.0, 0.0]), 0);
        // Every machine's: the same byte again.
        assert_eq!(sink.byte(root(5.3, 13.0)), crest);
    }

    /// A cliff's edge is wrong by a share of its drop at the finest grid already (a 4 m drop a metre past the
    /// edge: 2 m at 2 m, 2.25 m at 16 m, and the morph's spread over it): its knee is the earliest, so its tree
    /// sinks by its most at any grid.
    #[test]
    fn a_tree_at_a_cliffs_edge_takes_the_earliest_knee() {
        let field = field(|x, _| if x < 10.0 { 20.0 } else { 16.0 });
        let sink = TerrainSink::new(&field).expect("cells");
        let byte = sink.byte([9.0, 20.0, 5.0]);
        for &grid in &GRIDS {
            let error = error(&sink, 9.0, 5.0, grid);
            assert!(error <= sink_metres(byte, grid), "{grid} m");
        }
        let spread = 2.0 * MORPH_SPREAD * 4.0;
        assert!((error(&sink, 9.0, 5.0, 2.0) - (2.0 + spread)).abs() < 1e-3);
        assert!((error(&sink, 9.0, 5.0, 16.0) - (2.25 + spread)).abs() < 1e-3);
        assert_eq!(byte >> 5, 0, "{byte}");
        assert_eq!(sink_metres(byte, 2.0), sink_metres(byte, 64.0));
        let worst = GRIDS.iter().fold(0.0f32, |worst, &grid| worst.max(error(&sink, 9.0, 5.0, grid)));
        assert_eq!(sink.bound([9.0, 20.0, 5.0]), (byte, worst));
        // A drop of 40 m errs past what the byte holds: it saturates at its most, and `bound` says by how much.
        let field = self::field(|x, _| if x < 10.0 { 56.0 } else { 16.0 });
        let sink = TerrainSink::new(&field).expect("cells");
        let (byte, most) = sink.bound([9.0, field.height_at(9.0, 5.0).unwrap(), 5.0]);
        assert_eq!(sink_metres(byte, 64.0), MOST);
        assert!(most > MOST, "{most}");
    }
}
