//! Height fields (M6 W12b): a grid of 16-bit heights as a static collider, cut into two triangles a square
//! only where a query reaches it, and tested through the same narrow tests as a mesh's triangles.
//!
//! # The grid
//!
//! A [`HeightField`]'s sample `(i, j)` stands at `(i × spacing, height, j × spacing)` in its collider's space,
//! `i` along +X and `j` along +Z, so its sample (0, 0) is the collider's origin. A height is
//! `min + value × (max − min) / 65,535`, worked in `f64` and narrowed once ([`HeightField::height`]): the
//! cooked terrain's own rule (`sapphire_zone::terrain::metres`, which `sapphire_gameplay`'s tests hold this to,
//! since this crate never sees the zone's types), so 0 is `min` exactly and 65,535 is `max` exactly.
//!
//! # The diagonal
//!
//! Every square is cut along the diagonal from its −X −Z sample `(i, j)` to its +X +Z sample `(i + 1, j + 1)`,
//! into `[(i, j), (i, j + 1), (i + 1, j + 1)]` and `[(i, j), (i + 1, j + 1), (i + 1, j)]`, each counter-clockwise
//! seen from above, so both face +Y ([`HeightField::square`]). It's the rule `sapphire_zone::terrain` names for
//! everything that triangulates terrain (this, the nav bake, the drawn patches), so all of them stand on the
//! same ground.
//!
//! # Holes
//!
//! A square whose hole bit is set has no triangles: nothing meets it, so a body falls through it and a ray
//! passes. Its samples still bound the squares around it.
//!
//! # Queries
//!
//! Nothing is stored but the heights and the holes, no triangles and no tree. Jolt holds a copy of both as a shape of
//! our own (`sapphire_jolt_sys`' `cpp/field.h`), which cuts by the same two rules and gives Jolt the triangles
//! of only the squares a query reaches. A ray meets them here, as [`HeightField::square`] cuts them. Jolt's own height
//! field won't do: it rounds heights to steps of its own, marks a hole by a sample and not by a square, and takes
//! only as many columns as rows.
//!
//! A sweep counts the triangles it meets in [`PhysicsStats::narrow_tests`] as a mesh's triangles count, and a ray
//! counts its field once, as it counts a mesh. Memory is the heights and the holes, twice: a 65 × 65 field (a 64 m
//! cell at 1 m) is 8,450 bytes of heights and 512 of holes. Both are shared (`Arc`), so a clone of a field adds none:
//! a terrain zone's navmesh reads its ground's heights from the collision world's own fields
//! ([`HeightField::height_at`], M6 W12c).
//!
//! [`PhysicsStats::narrow_tests`]: crate::PhysicsStats::narrow_tests

use std::sync::Arc;

use glam::Vec3;
use sapphire_colliders::document::{MAX_COORDINATE, MIN_EXTENT};

use crate::bounds::Aabb;

/// A grid of heights for a static collider (M6 W12b): sample `(i, j)` stands at `(i × spacing, height,
/// j × spacing)` in its collider's space, and each square between four samples is two triangles cut on the
/// diagonal from its −X −Z sample to its +X +Z sample ([`Self::square`]), as `sapphire_zone::terrain` cuts every
/// terrain's, unless it's a hole, which has none. A query keeps no triangles: it makes a square's as it reaches
/// it. See the crate's "Static shapes".
#[derive(Clone, Debug, PartialEq)]
pub struct HeightField {
    /// Between neighbouring samples, along X and along Z, in metres.
    pub spacing: f32,
    /// Samples along X: at least 2.
    pub columns: u32,
    /// Samples along Z: at least 2.
    pub rows: u32,
    /// What a height of 0 is, in metres.
    pub height_min: f32,
    /// What a height of 65,535 is, in metres: above `height_min`.
    pub height_max: f32,
    /// `columns × rows`, row after row along +Z, each along +X from sample (0, 0). Shared, so a clone of the
    /// field reads the same heights rather than copying them.
    pub heights: Arc<[u16]>,
    /// A bit a square, `(columns − 1) × (rows − 1)` of them in the heights' order by each square's −X −Z
    /// sample: bit `q % 32` of word `q / 32`, set where the ground has a hole. Spare bits are clear. Shared, as
    /// the heights are.
    pub holes: Arc<[u32]>,
}

impl HeightField {
    /// How many words a field holds its holes in.
    #[must_use]
    pub fn hole_words(columns: u32, rows: u32) -> usize {
        squares(columns, rows).div_ceil(32)
    }

    /// The height of sample `(i, j)`, in metres: `i` below [`Self::columns`] and `j` below [`Self::rows`].
    #[must_use]
    pub fn height(&self, i: u32, j: u32) -> f32 {
        let (min, max) = (f64::from(self.height_min), f64::from(self.height_max));
        decode(self.heights[(j * self.columns + i) as usize], min, max - min)
    }

    /// Whether the square whose −X −Z sample is `(i, j)` is a hole: `i` and `j` below their counts less one.
    #[must_use]
    pub fn is_hole(&self, i: u32, j: u32) -> bool {
        let square = (j * (self.columns - 1) + i) as usize;
        self.holes[square / 32] >> (square % 32) & 1 == 1
    }

    /// The ground's height at `(x, z)` in the collider's space, in metres, on the square's triangles
    /// ([`Self::square`]'s cut); `None` over a hole, or where `x` or `z` isn't finite. A point past an edge reads
    /// the edge's height, as the cooked terrain's own `height_at` reads a point at its cell's far edge: a caller
    /// finds the field first. It's that function's arithmetic exactly, so the two answer the same bits (M6 W12c,
    /// held by `sapphire_pipeline`'s terrain tests): corners by [`Self::height`] (`f64`, narrowed once), then
    /// plain `f32` `+ - * /`, `floor` and `clamp`, each IEEE-exact, with no fused multiply-add (Rust never
    /// contracts one on its own); `floor` may be the C library's `floorf` (x86-64's baseline has no rounding
    /// instruction), which is exact in every library, so every machine answers the same.
    #[must_use]
    pub fn height_at(&self, x: f32, z: f32) -> Option<f32> {
        if !(x.is_finite() && z.is_finite()) {
            return None;
        }
        let spacing = self.spacing;
        // Where in the field, in squares: the far edge belongs to the last square.
        let along = |at: f32, samples: u32| (at / spacing).clamp(0.0, (samples - 1) as f32);
        let (u, v) = (along(x, self.columns), along(z, self.rows));
        let (i, j) = ((u.floor() as u32).min(self.columns - 2), (v.floor() as u32).min(self.rows - 2));
        if self.is_hole(i, j) {
            return None;
        }
        let (u, v) = (u - i as f32, v - j as f32);
        let height = |di: u32, dj: u32| self.height(i + di, j + dj);
        // The diagonal runs from (0, 0) to (1, 1): the first triangle holds v >= u, the second u >= v.
        let (h00, h11) = (height(0, 0), height(1, 1));
        Some(if v >= u {
            h00 + v * (height(0, 1) - h00) + u * (h11 - height(0, 1))
        } else {
            h00 + u * (height(1, 0) - h00) + v * (h11 - height(1, 0))
        })
    }

    /// The square whose −X −Z sample is `(i, j)`, as its two triangles in the collider's space,
    /// `[(i, j), (i, j + 1), (i + 1, j + 1)]` and `[(i, j), (i + 1, j + 1), (i + 1, j)]`, each counter-clockwise
    /// seen from above; or `None` for a hole. What a tool draws, and what every query meets.
    #[must_use]
    pub fn square(&self, i: u32, j: u32) -> Option<[[Vec3; 3]; 2]> {
        (!self.is_hole(i, j)).then(|| [self.half_square(i, j, 0), self.half_square(i, j, 1)])
    }

    /// The first or the second triangle of a square that's no hole.
    fn half_square(&self, i: u32, j: u32, half: u32) -> [Vec3; 3] {
        let corner =
            |i: u32, j: u32| Vec3::new(i as f32 * self.spacing, self.height(i, j), j as f32 * self.spacing);
        let (low, high) = (corner(i, j), corner(i + 1, j + 1));
        if half == 0 { [low, corner(i, j + 1), high] } else { [low, high, corner(i + 1, j)] }
    }

    /// A triangle as Jolt numbers it: two a square, the holes' too, the squares in [`Self::holes`]' order.
    pub(crate) fn triangle(&self, index: u32) -> [Vec3; 3] {
        let (square, across) = (index / 2, self.columns - 1);
        self.half_square(square % across, square / across, index % 2)
    }

    /// Its bounds in its collider's space.
    pub(crate) fn bounds(&self) -> Aabb {
        let (min, span) =
            (f64::from(self.height_min), f64::from(self.height_max) - f64::from(self.height_min));
        let (low, high) =
            self.heights.iter().fold((u16::MAX, 0), |(low, high), &value| (low.min(value), high.max(value)));
        let far = |count: u32| (count - 1) as f32 * self.spacing;
        Aabb::new(
            Vec3::new(0.0, decode(low, min, span), 0.0),
            Vec3::new(far(self.columns), decode(high, min, span), far(self.rows)),
        )
    }

    /// What's wrong with it as a collider's geometry, if anything.
    pub(crate) fn check(&self) -> Result<(), String> {
        let Self { spacing, columns, rows, height_min, height_max, .. } = *self;
        if !(spacing.is_finite() && spacing >= MIN_EXTENT) {
            return Err(format!("its spacing {spacing} m isn't finite and at least {MIN_EXTENT} m"));
        }
        if columns < 2 || rows < 2 {
            return Err(format!("{columns} × {rows} samples is less than a square"));
        }
        let reach = |count: u32| (count - 1) as f32 * spacing;
        if reach(columns) > MAX_COORDINATE || reach(rows) > MAX_COORDINATE {
            return Err(format!(
                "{columns} × {rows} samples {spacing} m apart reach past {MAX_COORDINATE} m"
            ));
        }
        let real = |value: f32| value.is_finite() && value.abs() <= MAX_COORDINATE;
        if !(real(height_min) && real(height_max) && height_min < height_max) {
            return Err(format!("its heights span {height_min} to {height_max} m"));
        }
        if columns.checked_mul(rows).is_none_or(|samples| self.heights.len() != samples as usize) {
            return Err(format!("{} heights aren't {columns} × {rows}", self.heights.len()));
        }
        if self.holes.len() != Self::hole_words(columns, rows) {
            return Err(format!("{} words of holes don't hold its squares", self.holes.len()));
        }
        let squares = squares(columns, rows);
        if !squares.is_multiple_of(32) && self.holes.last().is_some_and(|word| word >> (squares % 32) != 0) {
            return Err("it sets a spare bit of its holes".to_owned());
        }
        Ok(())
    }
}

fn squares(columns: u32, rows: u32) -> usize {
    (columns as usize - 1) * (rows as usize - 1)
}

/// [`HeightField::height`]'s rule, with `span` the range's `max − min`, exact in `f64` from two `f32`s.
fn decode(value: u16, min: f64, span: f64) -> f32 {
    (min + f64::from(value) * span / f64::from(u16::MAX)) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 3 × 2 square field rising along X, with its middle square of the first row a hole.
    fn field() -> HeightField {
        let heights = (0..3u16).flat_map(|j| (0..4u16).map(move |i| i * 1_000 + j)).collect();
        HeightField {
            spacing: 2.0,
            columns: 4,
            rows: 3,
            height_min: -1.0,
            height_max: 64.0,
            heights,
            holes: vec![0b10].into(),
        }
    }

    /// A height inside a square is on its triangles, the diagonal's two sides each on its own; a hole has none,
    /// and a point past an edge reads the edge's.
    #[test]
    fn a_height_is_on_the_squares_triangles() {
        let field = field();
        let at = |i: u32, j: u32| field.height(i, j);
        assert_eq!(field.height_at(4.0, 2.0), Some(at(2, 1)), "a sample");
        // Square (2, 1) spans x 4..6, z 2..4: a point a quarter in along X and three quarters along Z is on
        // the first triangle (v >= u), one the other way round on the second.
        let first = at(2, 1) + 0.75 * (at(2, 2) - at(2, 1)) + 0.25 * (at(3, 2) - at(2, 2));
        assert_eq!(field.height_at(4.5, 3.5), Some(first));
        let second = at(2, 1) + 0.75 * (at(3, 1) - at(2, 1)) + 0.25 * (at(3, 2) - at(3, 1));
        assert_eq!(field.height_at(5.5, 2.5), Some(second));
        assert_eq!(field.height_at(3.0, 1.0), None, "the hole");
        let near =
            |x: f32, z: f32, height: f32| (field.height_at(x, z).expect("ground") - height).abs() < 1e-4;
        assert!(near(6.0, 4.0, at(3, 2)), "the far corner");
        assert!(near(9.0, -1.0, at(3, 0)), "past an edge, the edge's");
        assert_eq!(field.height_at(f32::NAN, 1.0), None);
    }

    #[test]
    fn a_square_is_cut_from_its_low_corner_to_its_high_one_facing_up() {
        let field = field();
        let [first, second] = field.square(2, 1).expect("not a hole");
        let at = |i: u32, j: u32| Vec3::new(i as f32 * 2.0, field.height(i, j), j as f32 * 2.0);
        assert_eq!(first, [at(2, 1), at(2, 2), at(3, 2)]);
        assert_eq!(second, [at(2, 1), at(3, 2), at(3, 1)]);
        for [a, b, c] in [first, second] {
            assert!((b - a).cross(c - a).y > 0.0, "counter-clockwise from above");
        }
        assert_eq!(field.square(1, 0), None, "the hole");
        assert!(field.square(0, 0).is_some() && field.square(1, 1).is_some());
        // By number, as Jolt names them: row 1 starts at the fourth square.
        assert_eq!([field.triangle(10), field.triangle(11)], [first, second]);
    }

    #[test]
    fn heights_decode_by_the_cooked_rule_exactly_at_both_ends() {
        let mut field = field();
        Arc::make_mut(&mut field.heights)[0] = 0;
        Arc::make_mut(&mut field.heights)[1] = u16::MAX;
        assert_eq!(field.height(0, 0), -1.0);
        assert_eq!(field.height(1, 0), 64.0);
        // One step: 65 m over 65,535.
        Arc::make_mut(&mut field.heights)[1] = 1;
        assert_eq!(field.height(1, 0), (-1.0f64 + 65.0 / 65_535.0) as f32);
    }

    #[test]
    fn a_bad_field_is_refused_by_what_is_wrong() {
        let refused = |edit: fn(&mut HeightField)| {
            let mut field = field();
            edit(&mut field);
            field.check().expect_err("refused")
        };
        assert!(refused(|f| f.spacing = 0.0).contains("spacing"));
        assert!(refused(|f| f.columns = 1).contains("less than a square"));
        assert!(refused(|f| f.heights = f.heights[..3].into()).contains("heights"));
        assert!(refused(|f| f.holes = [&f.holes[..], &[0]].concat().into()).contains("holes"));
        assert!(refused(|f| Arc::make_mut(&mut f.holes)[0] = 1 << 6).contains("spare bit"));
        assert!(refused(|f| f.height_max = f.height_min).contains("span"));
        assert!(refused(|f| f.spacing = 10_000.0).contains("reach past"));
        assert!(field().check().is_ok());
    }
}
