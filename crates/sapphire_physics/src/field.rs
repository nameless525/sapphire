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
//! # Walks
//!
//! Nothing is stored but the heights and the holes: no triangles, no tree. A query visits only the squares its
//! box reaches, and decodes their corners there.
//!
//! - **A sweep or a ray** goes a line of squares at a time along the axis it moves on most, X or Z, nearest
//!   line first and, across each, the squares its box meets while it crosses that line, nearest first too. Each
//!   square's two triangles go through [`narrow::sweep`] (a ray, through `parry3d`'s triangle ray cast, as a
//!   mesh's does), and a hit narrows what the walk has left: a line its box only reaches past the best hit ends
//!   it. A square whose heights all lie above or below where the box passes over it isn't tested.
//! - **An overlap** tests the squares under its box.
//!
//! A walk widens every box by [`MARGIN`] before choosing squares, so rounding can't leave out one a shape
//! touches: the price is a test of a neighbour now and then. Along Y it widens by more where the field's heights
//! are large enough for an `f32`'s step to near the margin, past 2,048 m (`Field::height_margin`): X and Z are
//! the cell's own, never more than its size, but a cell stands at y = 0 and its heights are the world's.
//!
//! # Cost
//!
//! Two narrow tests a square reached; a sweep counts them in [`PhysicsStats::narrow_tests`] as a mesh's
//! triangles count, and a ray counts its field once, as it counts a mesh. Memory is the heights and the holes:
//! a 65 × 65 field (a 64 m cell at 1 m) is 8,450 bytes of heights and 512 of holes. Both are shared (`Arc`), so
//! a clone of a field adds none: a terrain zone's navmesh reads its ground's heights from the collision world's
//! own fields ([`HeightField::height_at`], M6 W12c).
//!
//! [`PhysicsStats::narrow_tests`]: crate::PhysicsStats::narrow_tests

use std::sync::Arc;

use glam::Vec3;
use parry3d::bounding_volume::Aabb;
use parry3d::math::Pose as ParryPose;
use parry3d::query::{self, Ray, RayCast, RayIntersection};
use parry3d::shape::{Shape as ParryShape, Triangle};
use sapphire_colliders::document::{MAX_COORDINATE, MIN_EXTENT};

use crate::narrow::{self, Contact, Core, Sweep};
use crate::query::past;
use crate::shape::Convex;

/// How far past a box's edges a walk looks, in metres: more than rounding moves a box or a square's edge in a
/// field as large as a zone, so no square a shape touches is ever left out. Heights past 2,048 m look further
/// ([`height_margin`]).
const MARGIN: f32 = 1e-3;

/// How far past a box's bottom and top a walk looks, in a field whose heights reach `height_min` and
/// `height_max`: [`MARGIN`], or four steps of an `f32` at the larger height's size where that's more, as it is
/// past 2,048 m (a step is 0.98 mm at 8,192 m and 1.95 mm at 16,384 m, the most a document may name).
fn height_margin(height_min: f32, height_max: f32) -> f32 {
    MARGIN.max(4.0 * f32::EPSILON * height_min.abs().max(height_max.abs()))
}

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
    /// seen from above; or `None` for a hole. What a tool draws, and what every query meets: the queries cut each
    /// square again for themselves, with its lowest and highest heights beside, and the two cuts are held equal by
    /// the tests that build a mesh from this one and hold every query over a field to it (`tests/field.rs`).
    #[must_use]
    pub fn square(&self, i: u32, j: u32) -> Option<[[Vec3; 3]; 2]> {
        if self.is_hole(i, j) {
            return None;
        }
        let corner =
            |i: u32, j: u32| Vec3::new(i as f32 * self.spacing, self.height(i, j), j as f32 * self.spacing);
        let [p00, p10, p01, p11] = [corner(i, j), corner(i + 1, j), corner(i, j + 1), corner(i + 1, j + 1)];
        Some([[p00, p01, p11], [p00, p11, p10]])
    }

    /// What's wrong with it as a collider's geometry, if anything.
    fn check(&self) -> Result<(), String> {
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

/// One square of a field, as a walk meets it.
#[derive(Clone, Copy)]
struct Square {
    triangles: [Triangle; 2],
    /// Its lowest and highest corner, in metres.
    low: f32,
    high: f32,
}

/// A static collider's height field, with what its queries read often.
#[derive(Clone)]
pub(crate) struct Field {
    shape: HeightField,
    min: f64,
    span: f64,
    /// Its bounds in its collider's space.
    bounds: Aabb,
    /// How far past a box's bottom and top a walk looks ([`height_margin`]).
    height_margin: f32,
}

impl Field {
    pub(crate) fn new(shape: HeightField) -> Result<Self, String> {
        shape.check()?;
        let (min, span) =
            (f64::from(shape.height_min), f64::from(shape.height_max) - f64::from(shape.height_min));
        let (low, high) =
            shape.heights.iter().fold((u16::MAX, 0), |(low, high), &value| (low.min(value), high.max(value)));
        let far = |count: u32| (count - 1) as f32 * shape.spacing;
        let bounds = Aabb::new(
            Vec3::new(0.0, decode(low, min, span), 0.0),
            Vec3::new(far(shape.columns), decode(high, min, span), far(shape.rows)),
        );
        let height_margin = height_margin(shape.height_min, shape.height_max);
        Ok(Self { shape, min, span, bounds, height_margin })
    }

    pub(crate) fn shape(&self) -> &HeightField {
        &self.shape
    }

    /// Its bounds in the world, at `pose`.
    pub(crate) fn aabb(&self, pose: &ParryPose) -> Aabb {
        self.bounds.transform_by(pose)
    }

    fn height(&self, i: u32, j: u32) -> f32 {
        decode(self.shape.heights[(j * self.shape.columns + i) as usize], self.min, self.span)
    }

    /// The square at `(i, j)`, which must be one, or `None` for a hole: [`HeightField::square`]'s triangles, cut
    /// here again to keep its heights' span beside them. The two cuts are held equal by the mesh comparisons in
    /// `tests/field.rs`, whose mesh is [`HeightField::square`]'s and whose queries meet this one's.
    fn square(&self, i: u32, j: u32) -> Option<Square> {
        if self.shape.is_hole(i, j) {
            return None;
        }
        let spacing = self.shape.spacing;
        let [h00, h10, h01, h11] =
            [self.height(i, j), self.height(i + 1, j), self.height(i, j + 1), self.height(i + 1, j + 1)];
        let (x0, x1) = (i as f32 * spacing, (i + 1) as f32 * spacing);
        let (z0, z1) = (j as f32 * spacing, (j + 1) as f32 * spacing);
        let [p00, p10, p01, p11] =
            [Vec3::new(x0, h00, z0), Vec3::new(x1, h10, z0), Vec3::new(x0, h01, z1), Vec3::new(x1, h11, z1)];
        Some(Square {
            triangles: [Triangle::new(p00, p01, p11), Triangle::new(p00, p11, p10)],
            low: h00.min(h10).min(h01).min(h11),
            high: h00.max(h10).max(h01).max(h11),
        })
    }

    /// The squares along one axis, of `count`, that `lo..=hi` reaches once widened by [`MARGIN`], as a
    /// half-open range.
    fn span(&self, lo: f32, hi: f32, count: u32) -> Option<(u32, u32)> {
        let first = ((lo - MARGIN) / self.shape.spacing).floor();
        let last = ((hi + MARGIN) / self.shape.spacing).floor();
        let end = (count - 1) as f32;
        if first.is_nan() || last.is_nan() || first > last || last < 0.0 || first > end {
            return None;
        }
        Some((first.max(0.0) as u32, last.min(end) as u32 + 1))
    }

    /// Every square under `area`, in its space, that its heights reach, in no order that matters.
    fn squares_under(&self, area: &Aabb, mut visit: impl FnMut(&Square)) {
        let (columns, rows) = (self.shape.columns - 1, self.shape.rows - 1);
        let (Some((i0, i1)), Some((j0, j1))) =
            (self.span(area.mins.x, area.maxs.x, columns), self.span(area.mins.z, area.maxs.z, rows))
        else {
            return;
        };
        for j in j0..j1 {
            for i in i0..i1 {
                if let Some(square) = self.square(i, j)
                    && square.low <= area.maxs.y + self.height_margin
                    && square.high >= area.mins.y - self.height_margin
                {
                    visit(&square);
                }
            }
        }
    }

    /// Walks the squares `start` reaches moving along the unit `direction`, both in its space, as far as
    /// `reach` (see "Walks" in the [module docs](self)). `visit` tests a square against the best distance so
    /// far and returns the best after it.
    fn sweep_squares(
        &self,
        start: &Aabb,
        direction: Vec3,
        reach: f32,
        mut visit: impl FnMut(&Square, f32) -> f32,
    ) {
        let margin = Vec3::new(MARGIN, self.height_margin, MARGIN);
        let (lo, hi) = ((start.mins - margin).to_array(), (start.maxs + margin).to_array());
        let d = direction.to_array();
        // The axis it moves on most, X or Z, and the other.
        let (a, c) = if d[0].abs() >= d[2].abs() { (0, 2) } else { (2, 0) };
        let count = |axis: usize| if axis == 0 { self.shape.columns - 1 } else { self.shape.rows - 1 };
        let spacing = self.shape.spacing;
        let travel = d[a] * reach;
        let Some((first, last)) = self.span(lo[a] + travel.min(0.0), hi[a] + travel.max(0.0), count(a))
        else {
            return;
        };
        let mut best = reach;
        for n in 0..last - first {
            let line = if d[a] >= 0.0 { first + n } else { last - 1 - n };
            // When the box overlaps this line: always, for a box that doesn't move along it.
            let (enter, leave) = if d[a] == 0.0 {
                (0.0, best)
            } else {
                let [t0, t1] =
                    [(line as f32 * spacing - hi[a]) / d[a], ((line + 1) as f32 * spacing - lo[a]) / d[a]];
                (t0.min(t1), t0.max(t1))
            };
            if enter > best {
                // Lines come nearest first, so every later one starts later still.
                break;
            }
            let (from, to) = (enter.max(0.0), leave.min(best));
            if from > to {
                continue;
            }
            let moved = |axis: usize| {
                let [p, q] = [from * d[axis], to * d[axis]];
                (lo[axis] + p.min(q), hi[axis] + p.max(q))
            };
            let (across_lo, across_hi) = moved(c);
            let (below, above) = moved(1);
            let Some((k0, k1)) = self.span(across_lo, across_hi, count(c)) else { continue };
            for m in 0..k1 - k0 {
                let k = if d[c] >= 0.0 { k0 + m } else { k1 - 1 - m };
                let (i, j) = if a == 0 { (line, k) } else { (k, line) };
                if let Some(square) = self.square(i, j)
                    && square.low <= above
                    && square.high >= below
                {
                    best = visit(&square, best);
                }
            }
        }
    }

    /// A ray's first hit strictly nearer than `bound`, the field at `pose`, in the world: what `parry3d`'s
    /// `cast_ray_and_get_normal` answers for a mesh, whose walk keeps only what's nearer than its bound too.
    pub(crate) fn cast_ray(&self, pose: &ParryPose, ray: &Ray, bound: f32) -> Option<RayIntersection> {
        let local = ray.inverse_transform_by(pose);
        let point = Aabb::new(local.origin, local.origin);
        let mut hit: Option<RayIntersection> = None;
        self.sweep_squares(&point, local.dir, bound, |square, mut best| {
            for triangle in &square.triangles {
                if let Some(found) = triangle.cast_local_ray_and_get_normal(&local, best, true)
                    && found.time_of_impact < best
                {
                    best = found.time_of_impact;
                    hit = Some(found);
                }
            }
            best
        });
        hit.map(|hit| hit.transform_by(pose))
    }

    /// Whether `shape` at `at` meets any of its triangles, the field at `pose`.
    pub(crate) fn intersects(&self, pose: &ParryPose, at: &ParryPose, shape: &dyn ParryShape) -> bool {
        let local = pose.inv_mul(at);
        let area = shape.compute_aabb(&local);
        let mut found = false;
        self.squares_under(&area, |square| {
            found |= !found
                && square.triangles.iter().any(|triangle| {
                    query::intersection_test(&local, shape, &ParryPose::IDENTITY, triangle)
                        .is_ok_and(|result| result.intersecting)
                });
        });
        found
    }

    /// A sweep over its triangles, as a mesh's (`sweep_mesh`): everything in its space until the end.
    #[expect(clippy::too_many_arguments, reason = "a mesh's sweep's arguments, and the field's pose")]
    pub(crate) fn sweep(
        &self,
        pose: &ParryPose,
        mover: &Convex,
        start: &ParryPose,
        direction: Vec3,
        reach: f32,
        separating_passes: bool,
        tests: &mut u32,
    ) -> Option<Sweep> {
        let local_start = pose.inv_mul(start);
        let local_direction = pose.rotation.inverse() * direction;
        let core = mover.core();
        let mut hit: Option<Sweep> = None;
        self.sweep_squares(&mover.aabb(&local_start), local_direction, past(reach), |square, mut best| {
            for triangle in square.triangles {
                *tests += 1;
                let triangle = Core::triangle(triangle);
                if let Some(sweep) = narrow::sweep(
                    &triangle,
                    &ParryPose::IDENTITY,
                    &core,
                    &local_start,
                    local_direction,
                    best,
                    separating_passes,
                ) && sweep.distance < best
                {
                    best = sweep.distance;
                    hit = Some(sweep);
                }
            }
            best
        });
        let sweep = hit?;
        Some(Sweep {
            normal: pose.rotation * sweep.normal,
            point: pose.transform_point(sweep.point),
            ..sweep
        })
    }

    /// The deepest overlap among the triangles under a sphere or capsule's box, as a mesh's
    /// (`deepest_in_mesh`).
    pub(crate) fn deepest(
        &self,
        pose: &ParryPose,
        mover: &Convex,
        core: &Core,
        at: &ParryPose,
        tests: &mut u32,
    ) -> Option<Contact> {
        let local = pose.inv_mul(at);
        let mut deepest: Option<Contact> = None;
        self.squares_under(&mover.aabb(&local), |square| {
            for triangle in square.triangles {
                *tests += 1;
                let triangle = Core::triangle(triangle);
                if let Some(contact) = narrow::contact(&triangle, &ParryPose::IDENTITY, core, &local, 0.0)
                    && deepest.is_none_or(|known| contact.separation < known.separation)
                {
                    deepest = Some(contact);
                }
            }
        });
        let deepest = deepest?;
        Some(Contact {
            normal: pose.rotation * deepest.normal,
            point: pose.transform_point(deepest.point),
            separation: deepest.separation,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A walk looks past a box's bottom and top by at least four steps of an `f32` at the field's largest height,
    /// and by the margin alone in any field below 2,048 m, as every one so far is.
    #[test]
    fn the_height_margin_outgrows_an_f32_step_at_every_height() {
        for (min, max) in [(-16.0, 48.0), (-2_000.0, 2_040.0), (0.0, 8_192.0), (-16_384.0, 16_000.0)] {
            let top: f32 = f32::max(f32::abs(min), max);
            let step = f32::from_bits(top.to_bits() + 1) - top;
            let margin = height_margin(min, max);
            assert!(margin >= MARGIN && margin >= 4.0 * step, "{min}..{max}: {margin} for a step of {step}");
        }
        assert_eq!(height_margin(-16.0, 48.0), MARGIN);
        assert_eq!(height_margin(-2_000.0, 2_040.0), MARGIN);
        assert!(height_margin(-16_384.0, 0.0) > MARGIN);
    }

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
            Field::new(field).err().expect("refused")
        };
        assert!(refused(|f| f.spacing = 0.0).contains("spacing"));
        assert!(refused(|f| f.columns = 1).contains("less than a square"));
        assert!(refused(|f| f.heights = f.heights[..3].into()).contains("heights"));
        assert!(refused(|f| f.holes = [&f.holes[..], &[0]].concat().into()).contains("holes"));
        assert!(refused(|f| Arc::make_mut(&mut f.holes)[0] = 1 << 6).contains("spare bit"));
        assert!(refused(|f| f.height_max = f.height_min).contains("span"));
        assert!(refused(|f| f.spacing = 10_000.0).contains("reach past"));
        assert!(Field::new(field()).is_ok());
    }

    #[test]
    fn a_walk_visits_each_square_a_moving_box_meets_once_nearest_line_first() {
        let field = Field::new(HeightField { holes: vec![0].into(), ..field() }).expect("builds");
        // A box with no width moving along +X through the middle of the second row, from under the field's
        // lowest height to over its highest, so no square is passed over or under.
        let start = Aabb::new(Vec3::new(0.5, -2.0, 3.0), Vec3::new(0.5, 70.0, 3.0));
        let mut seen = Vec::new();
        field.sweep_squares(&start, Vec3::X, 4.0, |square, best| {
            seen.push((square.triangles[0].a.x / 2.0, square.triangles[0].a.z / 2.0));
            best
        });
        assert_eq!(seen, [(0.0, 1.0), (1.0, 1.0), (2.0, 1.0)]);
        // Back along −X, it meets them the other way round, and a best of 1 m stops it after the first line.
        let back = Aabb::new(Vec3::new(5.5, 0.0, 3.0), Vec3::new(5.5, 70.0, 3.0));
        let mut seen = Vec::new();
        field.sweep_squares(&back, Vec3::NEG_X, 6.0, |square, _| {
            seen.push(square.triangles[0].a.x / 2.0);
            0.2
        });
        assert_eq!(seen, [2.0]);
    }
}
