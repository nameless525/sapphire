//! The box's margin (M6 E3a): the bake grows a grid's authored box by whole cells, one or two a face,
//! until every lookup of the geometry inside the bounds lands at least a cell inside the box it cooks.
//!
//! The renderer fades the grid into the hemisphere over the last cell before the edge of the grid's
//! bricks (`ambient.wgsl`'s `grid_lookup`), and the bake can keep no brick past the box. A lookup reads
//! the grid at the surface pushed along its normal by `PROBE_NORMAL_BIAS` and toward the eye by
//! `PROBE_VIEW_BIAS`, in cells. So the room a face needs depends on which way the surface turns: the
//! ground over the floor is pushed away from it and needs 0.7 of a cell, a wall standing on it 1.1,
//! and a surface facing the face 1.4 (one cell, plus both biases toward it). The shipped grids' floors
//! sat a meter or so under their ground, and their ground took a half to three quarters of the grid's
//! light. Growing the box on the lattice its bounds set moves no probe: they stand where they did, and
//! those the floor avoided putting on a surface stay off it.

use std::fmt;

use glam::Vec3;
use sapphire_assets::probes::BRICK_CELLS;

use super::{BakeScene, BakeSettings, material};

/// `ambient.wgsl`'s `PROBE_NORMAL_BIAS`: how far a lookup moves along the surface's normal, in cells.
const NORMAL_BIAS: f32 = 0.3;
/// `ambient.wgsl`'s `PROBE_VIEW_BIAS`: how far a lookup moves toward the eye, in cells.
const VIEW_BIAS: f32 = 0.1;
/// How far a box's face may fall short of what a lookup needs, in cells: float rounding, no more.
const SLACK: f32 = 1e-3;

/// Whole cells a bake grows its box past the authored bounds, per face: 0, 1 or 2.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Growth {
    /// Below the bounds' min, along x, y and z.
    pub below: [u32; 3],
    /// Past the bounds' max, along x, y and z.
    pub above: [u32; 3],
}

impl Growth {
    /// What `settings`' box needs over `scene`: on each min face, the cells that put every lookup of
    /// the geometry inside the bounds a cell inside it ([`reach`]); then on each max face, judged on
    /// where the bricks end from the grown min (a floor's growth can pull the rounded-up top down a
    /// cell), the fewest cells that do the same there. Never shrinks the box; a box with nothing
    /// inside it doesn't grow.
    pub fn of(scene: &BakeScene, settings: &BakeSettings) -> Self {
        let Some((low, high)) = reach(scene, settings.min, settings.max, settings.spacing) else {
            return Self::default();
        };
        let spacing = settings.spacing;
        let below =
            [0, 1, 2].map(|axis| ((settings.min[axis] - low[axis]) / spacing - SLACK).ceil().max(0.0) as u32);
        let min = settings.min - cells(below, spacing);
        let above = [0, 1, 2].map(|axis| {
            (0..=2)
                .find(|&grown| {
                    let max = settings.max[axis] + grown as f32 * spacing;
                    bricks_end(min[axis], max, spacing) >= high[axis] - SLACK * spacing
                })
                .expect("what lies inside the bounds needs 1.4 cells at most past them")
        });
        Self { below, above }
    }

    pub fn is_none(&self) -> bool {
        *self == Self::default()
    }

    /// `settings` with their box grown.
    pub fn apply(&self, settings: &BakeSettings) -> BakeSettings {
        BakeSettings {
            min: settings.min - cells(self.below, settings.spacing),
            max: settings.max + cells(self.above, settings.spacing),
            ..*settings
        }
    }
}

impl fmt::Display for Growth {
    /// The faces it grows, as `cook` reports them: "a cell past the bounds on -x and the floor, and
    /// two on the top".
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const FACES: [&str; 6] = ["-x", "+x", "the floor", "the top", "-z", "+z"];
        let grown =
            [self.below[0], self.above[0], self.below[1], self.above[1], self.below[2], self.above[2]];
        let faces = |cells: u32| {
            let faces: Vec<&str> =
                FACES.iter().zip(grown).filter(|&(_, grown)| grown == cells).map(|(&face, _)| face).collect();
            match faces.as_slice() {
                [] => None,
                [face] => Some((*face).to_owned()),
                [rest @ .., last] => Some(format!("{} and {last}", rest.join(", "))),
            }
        };
        match (faces(1), faces(2)) {
            (None, None) => write!(f, "nothing past the bounds"),
            (Some(one), None) => write!(f, "a cell past the bounds on {one}"),
            (None, Some(two)) => write!(f, "two cells past the bounds on {two}"),
            (Some(one), Some(two)) => write!(f, "a cell past the bounds on {one}, and two on {two}"),
        }
    }
}

/// `cells` cells along each axis, in meters.
fn cells(cells: [u32; 3], spacing: f32) -> Vec3 {
    Vec3::from(cells.map(|cells| cells as f32)) * spacing
}

/// Bricks of a box from `min` to `max` along one axis, at `spacing`: whole bricks, at least one.
pub(super) fn bricks_along(min: f32, max: f32, spacing: f32) -> f32 {
    ((max - min) / (spacing * BRICK_CELLS as f32)).ceil().max(1.0)
}

/// Where the bricks of a box from `min` to `max` end along one axis: the cooked box's max face.
fn bricks_end(min: f32, max: f32, spacing: f32) -> f32 {
    min + bricks_along(min, max, spacing) * spacing * BRICK_CELLS as f32
}

/// How far the box must reach, at `spacing`, for every lookup of `scene`'s geometry inside the
/// bounds `min..max` to land at least a cell inside it: per axis, the highest a min face may stand
/// and the lowest a max face may, or `None` if no geometry lies in the bounds. Each triangle is
/// clipped to the bounds and needs from each face a cell, plus what the biases push its lookups
/// toward that face (`toward`); a triangle facing away needs less. `probe_grid_room` checks the
/// cooked grids against it.
pub fn reach(scene: &BakeScene, min: Vec3, max: Vec3, spacing: f32) -> Option<(Vec3, Vec3)> {
    scene
        .triangles
        .iter()
        .filter_map(|triangle| {
            let (low, high) = clipped_bounds(triangle.positions, min, max)?;
            // A normalized interpolation can point farther toward a face than
            // any corner when other components cancel. Reserve the full bias
            // for smooth triangles and keep the tighter bound on flat surfaces.
            let [first, second, third] = triangle.normals;
            if first != second || first != third {
                let margin = Vec3::splat(spacing * (1.0 + NORMAL_BIAS + VIEW_BIAS));
                return Some((low - margin, high + margin));
            }
            let [a, b, c] = triangle.positions;
            let face = (b - a).cross(c - a).normalize_or_zero();
            let sides: &[f32] =
                if material(scene, triangle.material).two_sided { &[1.0, -1.0] } else { &[1.0] };
            let normals: Vec<Vec3> = triangle
                .normals
                .iter()
                .map(|normal| normal.normalize_or_zero())
                .chain([face])
                .filter(|normal| *normal != Vec3::ZERO)
                .flat_map(|normal| sides.iter().map(move |side| normal * side))
                .collect();
            // The room a face needs: a cell, and the most its lookups are pushed toward it.
            let need = |outward: f32, axis: usize| {
                let push = normals.iter().map(|normal| toward(outward * normal[axis])).fold(-1.0, f32::max);
                spacing * (1.0 + push)
            };
            let low = Vec3::from([0, 1, 2].map(|axis| low[axis] - need(-1.0, axis)));
            let high = Vec3::from([0, 1, 2].map(|axis| high[axis] + need(1.0, axis)));
            Some((low, high))
        })
        .reduce(|(low, high), (triangle_low, triangle_high)| (low.min(triangle_low), high.max(triangle_high)))
}

/// How far, in cells, a lookup of a surface whose normal has the cosine `facing` toward a face is
/// pushed toward it: the normal bias along it, and the view bias at most, from an eye that sees the
/// surface's front (straight at the face if the surface faces it, else along the surface).
fn toward(facing: f32) -> f32 {
    let view = if facing >= 0.0 { 1.0 } else { (1.0 - facing * facing).max(0.0).sqrt() };
    NORMAL_BIAS * facing + VIEW_BIAS * view
}

/// The bounds of `triangle` clipped to the box `min..max` (Sutherland–Hodgman, a face at a time), or
/// `None` if it misses it.
fn clipped_bounds(triangle: [Vec3; 3], min: Vec3, max: Vec3) -> Option<(Vec3, Vec3)> {
    let [a, b, c] = triangle;
    let (low, high) = (a.min(b).min(c), a.max(b).max(c));
    if low.cmpgt(max).any() || high.cmplt(min).any() {
        return None;
    }
    if low.cmpge(min).all() && high.cmple(max).all() {
        return Some((low, high));
    }
    // Each face clips off a corner at most, adding one: 3 + 6.
    let mut polygon = [Vec3::ZERO; 9];
    polygon[..3].copy_from_slice(&triangle);
    let mut count = 3;
    for axis in 0..3 {
        for (bound, keep_above) in [(min[axis], true), (max[axis], false)] {
            let inside = |point: Vec3| if keep_above { point[axis] >= bound } else { point[axis] <= bound };
            let mut clipped = [Vec3::ZERO; 9];
            let mut kept = 0;
            for i in 0..count {
                let (from, to) = (polygon[i], polygon[(i + 1) % count]);
                if inside(from) {
                    clipped[kept] = from;
                    kept += 1;
                }
                if inside(from) != inside(to) {
                    let t = (bound - from[axis]) / (to[axis] - from[axis]);
                    let mut crossing = from + (to - from) * t;
                    crossing[axis] = bound;
                    clipped[kept] = crossing;
                    kept += 1;
                }
            }
            (polygon, count) = (clipped, kept);
            if count == 0 {
                return None;
            }
        }
    }
    let corners = &polygon[..count];
    let low = corners.iter().fold(Vec3::INFINITY, |low, &corner| low.min(corner));
    let high = corners.iter().fold(Vec3::NEG_INFINITY, |high, &corner| high.max(corner));
    // A crossing is placed on its own face exactly; across the others it may round past one.
    Some((low.clamp(min, max), high.clamp(min, max)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probes::bake::BakeTriangle;

    fn scene(triangles: &[[Vec3; 3]]) -> BakeScene {
        BakeScene {
            triangles: triangles
                .iter()
                .map(|&positions| BakeTriangle {
                    positions,
                    normals: [Vec3::Y; 3],
                    uvs: Default::default(),
                    material: 0,
                })
                .collect(),
            ..BakeScene::default()
        }
    }

    #[test]
    fn a_triangle_is_clipped_to_the_box() {
        let (min, max) = (Vec3::splat(-1.0), Vec3::splat(1.0));
        // Wholly inside: its own bounds.
        let inside = [Vec3::new(-0.5, 0.0, 0.0), Vec3::new(0.5, 0.0, 0.0), Vec3::new(0.0, 0.5, 0.2)];
        assert_eq!(
            clipped_bounds(inside, min, max),
            Some((Vec3::new(-0.5, 0.0, 0.0), Vec3::new(0.5, 0.5, 0.2)))
        );
        // Its bounds overlap the box's corner, but the slanted triangle passes it by.
        let past = [Vec3::new(0.5, 3.0, 0.0), Vec3::new(3.0, 0.5, 0.0), Vec3::new(3.0, 3.0, 0.0)];
        assert_eq!(clipped_bounds(past, min, max), None);
        // A long sliver through the box: only what lies inside, not its bounds cut to the box, which
        // would reach 0.5 up; inside, it rises 0.5 m over each 8 m along its diagonal, to 0.3125.
        let sliver = [Vec3::new(-4.0, -4.0, 0.0), Vec3::new(4.0, 4.0, 0.0), Vec3::new(4.0, 4.0, 0.5)];
        let (low, high) = clipped_bounds(sliver, min, max).unwrap();
        assert!(low.abs_diff_eq(Vec3::new(-1.0, -1.0, 0.0), 1e-5), "{low}");
        assert!(high.abs_diff_eq(Vec3::new(1.0, 1.0, 0.3125), 1e-5), "{high}");
        // Touching a face counts.
        let touching = [Vec3::new(-0.5, -1.0, 0.0), Vec3::new(0.5, -1.0, 0.0), Vec3::new(0.0, -2.0, 0.0)];
        assert_eq!(clipped_bounds(touching, min, max).map(|(low, _)| low.y), Some(-1.0));
    }

    fn settings(min: Vec3, max: Vec3, spacing: f32) -> BakeSettings {
        BakeSettings {
            min,
            max,
            spacing,
            visibility_coefficients: 4,
            probe_rays: 16,
            surfel_rays: 16,
            surfel_spacing: 1.0,
            bounces: 1,
            bounce_strength: 1.0,
        }
    }

    /// A square `2 * half` across at height `y`, facing up or down, its corners' normals with it.
    fn level(y: f32, half: f32, up: bool) -> [BakeTriangle; 2] {
        let corner = |x: f32, z: f32| Vec3::new(x * half, y, z * half);
        let normal = if up { Vec3::Y } else { Vec3::NEG_Y };
        [
            [corner(-1.0, -1.0), corner(-1.0, 1.0), corner(1.0, 1.0)],
            [corner(-1.0, -1.0), corner(1.0, 1.0), corner(1.0, -1.0)],
        ]
        .map(|[a, b, c]| BakeTriangle {
            positions: if up { [a, b, c] } else { [c, b, a] },
            normals: [normal; 3],
            uvs: Default::default(),
            material: 0,
        })
    }

    fn levels(levels: &[(f32, f32, bool)]) -> BakeScene {
        BakeScene {
            triangles: levels.iter().flat_map(|&(y, half, up)| level(y, half, up)).collect(),
            ..BakeScene::default()
        }
    }

    #[test]
    fn the_box_grows_where_geometry_nears_it() {
        // A ground at y = 0 reaching past every side of the box, a block 2.5 m tall in its middle.
        let ground = [
            [Vec3::new(-20.0, 0.0, -20.0), Vec3::new(-20.0, 0.0, 20.0), Vec3::new(20.0, 0.0, 20.0)],
            [Vec3::new(-20.0, 0.0, -20.0), Vec3::new(20.0, 0.0, 20.0), Vec3::new(20.0, 0.0, -20.0)],
        ];
        let roof = [Vec3::new(-1.0, 2.5, -1.0), Vec3::new(-1.0, 2.5, 1.0), Vec3::new(1.0, 2.5, 1.0)];
        let scene = scene(&[ground[0], ground[1], roof]);
        // Its floor half a meter under the ground, which needs 0.7 of a cell: one cell. The ground
        // crosses -x and -z, where an eye past them pushes its lookups a tenth of a cell toward
        // them: 1.1 cells, two. Grown so, x runs from -6 m and its bricks end at 10, past the ground's
        // 6.5 by more than 1.1 cells; over the roof, they end 6.5 m up, 4 m past it.
        let tight = settings(Vec3::new(-4.0, -0.5, -4.0), Vec3::new(6.5, 4.0, 6.5), 1.0);
        let growth = Growth::of(&scene, &tight);
        assert_eq!(growth, Growth { below: [2, 1, 2], above: [0, 0, 0] });
        assert_eq!(growth.to_string(), "a cell past the bounds on the floor, and two on -x and -z");
        let grown = growth.apply(&tight);
        assert_eq!((grown.min, grown.max), (Vec3::new(-6.0, -1.5, -6.0), Vec3::new(6.5, 4.0, 6.5)));
        // A box with the room already, and an empty one, don't grow.
        assert!(
            Growth::of(&scene, &settings(Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 4.0, 30.0), 1.0))
                .is_none()
        );
        assert!(Growth::of(&scene, &settings(Vec3::splat(100.0), Vec3::splat(110.0), 1.0)).is_none());
        // The top, when the bricks end within 1.4 cells over the roof, which faces it.
        let low_top = settings(Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 3.0, 30.0), 1.0);
        assert_eq!(Growth::of(&scene, &low_top), Growth { below: [0; 3], above: [0, 1, 0] });
        assert_eq!(Growth::of(&scene, &low_top).to_string(), "a cell past the bounds on the top");
    }

    #[test]
    fn a_surface_facing_a_face_needs_its_biases_of_room() {
        let bounds = settings(Vec3::new(-10.0, 0.0, -10.0), Vec3::new(10.0, 10.0, 10.0), 1.0);
        // A ground 0.8 of a cell over the floor: its lookups are pushed up, away from it, so it has
        // the cell it needs.
        assert!(Growth::of(&levels(&[(0.8, 5.0, true)]), &bounds).is_none());
        // A ceiling facing the floor from 1.0 to 1.4 cells: its lookups are pushed toward the floor
        // by the normal bias and, at most, the view bias, into the last cell. It grows a cell.
        for height in [1.0, 1.2, 1.39] {
            let growth = Growth::of(&levels(&[(0.8, 5.0, true), (height, 1.0, false)]), &bounds);
            assert_eq!(growth, Growth { below: [0, 1, 0], above: [0; 3] }, "a ceiling {height} m up");
        }
        // From 1.41 cells, it has the room.
        assert!(Growth::of(&levels(&[(0.8, 5.0, true), (1.41, 1.0, false)]), &bounds).is_none());
    }

    #[test]
    fn interpolated_normals_have_room_even_when_their_sideways_components_cancel() {
        use crate::probes::bake::BakeMaterial;

        let bounds = settings(Vec3::ZERO, Vec3::splat(4.0), 1.0);
        let left = Vec3::new(-2.0, 0.5, -1.0).normalize();
        let right = Vec3::new(2.0, 0.5, -1.0).normalize();
        let view = Vec3::new(0.0, 0.25, -1.0).normalize();
        let at = |[a, b, c]: [Vec3; 3]| a * 0.48 + b * 0.02 + c * 0.5;
        for (x, two_sided) in [(1.5, false), (-0.25, true)] {
            for axis in [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z] {
                let reflect = |v: Vec3| v - 2.0 * axis * v.dot(axis);
                let positions = [Vec3::new(x, 2.0, 1.24), Vec3::splat(2.0), Vec3::new(2.5, 2.0, 1.24)]
                    .map(|p| 4.0 * axis + reflect(p));
                let mut scene = scene(&[positions]);
                scene.materials.push(BakeMaterial { two_sided, ..Default::default() });
                let normals = [left, left, right].map(reflect);
                scene.triangles[0].normals = normals;
                let grown = Growth::of(&scene, &bounds).apply(&bounds);
                assert_eq!(grown.min.fract(), Vec3::ZERO);
                // Evaluate the shader's lookup against the actual brick faces.
                let lookup = at(positions) + 0.3 * at(normals).normalize() + 0.1 * reflect(view);
                for i in 0..3 {
                    let end = bricks_end(grown.min[i], grown.max[i], 1.0);
                    assert!(lookup[i] - grown.min[i] >= 1.0 - SLACK);
                    assert!(end - lookup[i] >= 1.0 - SLACK);
                }
            }
        }
    }

    #[test]
    fn a_top_is_judged_on_the_bricks_the_grown_floor_ends() {
        // The hub's case, at 3 m: the bounds run from -1 to 6 m up, so the bricks end at 11 m. The
        // ground at 0 needs 0.7 of a cell from the floor, 2.1 m: the floor grows a cell, to -4, and
        // the bricks then end at 8. A roof facing up 4.5 m up needs 1.4 cells over it, to 8.7, so the
        // top grows a cell too, and the bricks end at 20.
        let hub = levels(&[(0.0, 5.0, true), (4.5, 1.0, true)]);
        let bounds = settings(Vec3::new(-20.0, -1.0, -20.0), Vec3::new(20.0, 6.0, 20.0), 3.0);
        let growth = Growth::of(&hub, &bounds);
        assert_eq!(growth, Growth { below: [0, 1, 0], above: [0, 1, 0] });
        assert_eq!(growth.to_string(), "a cell past the bounds on the floor and the top");
        // Without the ground, the floor stays and the bricks end at 11 m, 2.3 m past what the roof needs.
        assert!(Growth::of(&levels(&[(4.5, 1.0, true)]), &bounds).is_none());
    }
}
