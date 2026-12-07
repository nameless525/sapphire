//! The look-dev character's eye atlas (M6 A21): the shapes its expressions swap into its irises, a
//! placeholder painted here in code until real eye art comes (m6-plan §7).
//!
//! **`character/eye_atlas.png`** ([`eye_atlas_png`], 512 × 256, RGB, sRGB-encoded) is half the iris map's size
//! on each side, cut into a 2 × 2 grid of cells ([`EyeShape::ALL`], row by row). Each cell is the whole iris map
//! at a quarter of its size, which a placeholder's shapes need no more than (and which keeps what the heroine
//! holds resident small), so an expression's texture-transform bind of scale ½ and the cell's
//! [`offset`](EyeShape::offset) reads the cell where the iris map would be read: both irises, at
//! their own places (the parent's `IRISES`), drawn as the cell's shape. The iris material reads the
//! atlas in its expression slot (`EyeShading::atlas`), so its own map keeps its own coordinates.
//!
//! | Cell | Shape |
//! |---|---|
//! | top left | [`EyeShape::Heart`]: a pink heart with a glint, on the iris |
//! | top right | [`EyeShape::Star`]: a pale gold five-pointed star with a white heart, on the iris |
//! | bottom left | [`EyeShape::Spiral`]: a violet spiral on a pale iris |
//! | bottom right | [`EyeShape::Pinpoint`]: a pale iris with a ring and a pinpoint pupil |
//!
//! Every shape is a signed distance in the iris's own coordinates (−1 to 1 across it, y down),
//! smoothed over a few texels, and the only transcendentals are `sapphire_math::det`'s, so the
//! map is the same bytes on every platform.

use std::f32::consts::{PI, TAU};
use std::io;

use glam::{Vec2, Vec3};
use sapphire_math::det;

use super::{IRISES, png, rgb};
use crate::color::{linear_to_srgb, unorm8};
use crate::samples::noise::smoothstep;

/// The eye atlas, relative to the look-dev directory.
pub const EYE_ATLAS: &str = "character/eye_atlas.png";

/// The atlas's size: half the iris map's on each side, so each cell is it at a quarter of its size.
pub const EYE_ATLAS_SIZE: (u32, u32) = (512, 256);

/// A bind's scale onto one cell.
pub const EYE_ATLAS_SCALE: [f32; 2] = [0.5, 0.5];

/// A shape the atlas holds, one a cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EyeShape {
    Heart,
    Star,
    Spiral,
    Pinpoint,
}

impl EyeShape {
    /// Every shape, in cell order: row by row from the top left.
    pub const ALL: [Self; 4] = [Self::Heart, Self::Star, Self::Spiral, Self::Pinpoint];

    /// The texture-transform bind's offset onto this shape's cell, with [`EYE_ATLAS_SCALE`]: `uv ×
    /// ½ + offset`, in glTF's UV space (v down).
    pub fn offset(self) -> [f32; 2] {
        let cell = Self::ALL.iter().position(|&shape| shape == self).expect("every shape has a cell");
        [0.5 * (cell % 2) as f32, 0.5 * (cell / 2) as f32]
    }

    /// The shape's linear color at `q`, the iris's coordinates (−1 to 1 across it, y down), and `edge`,
    /// the width of a texel there.
    fn texel(self, q: Vec2, edge: f32) -> Vec3 {
        let inside = |distance: f32| 1.0 - smoothstep(-edge, edge, distance);
        match self {
            Self::Heart => {
                let heart = inside(heart_distance(q / 0.62 + Vec2::new(0.0, 0.12)) * 0.62);
                let glint = inside(q.distance(Vec2::new(-0.2, -0.22)) - 0.1);
                iris(q).lerp(rgb(255, 92, 146), heart).lerp(rgb(255, 240, 246), glint * heart)
            }
            Self::Star => {
                let star = inside(star_distance(q, 0.82, 0.36));
                let core = 1.0 - smoothstep(0.0, 0.3, q.length());
                let gold = rgb(255, 222, 128).lerp(rgb(255, 252, 236), core);
                iris(q).lerp(gold, star)
            }
            Self::Spiral => {
                let pitch = 0.24;
                let turn = det::atan2(q.x, -q.y) / TAU + 0.5;
                let along = q.length() / pitch - turn;
                let line = ((along - along.floor()) - 0.5).abs() * pitch - 0.045;
                let stroke = inside(line) * (1.0 - smoothstep(0.84, 0.9, q.length()));
                rim(rgb(226, 216, 240), q).lerp(rgb(70, 40, 110), stroke)
            }
            Self::Pinpoint => {
                let pupil = inside(q.length() - 0.16);
                let ring = inside((q.length() - 0.5).abs() - 0.035);
                let glint = inside(q.distance(Vec2::new(0.24, -0.3)) - 0.08);
                rim(rgb(232, 228, 242), q)
                    .lerp(rgb(150, 132, 186), ring)
                    .lerp(rgb(36, 24, 52), pupil)
                    .lerp(Vec3::ONE, glint)
            }
        }
    }
}

/// The atlas: see the [module docs](self).
pub fn eye_atlas_png() -> io::Result<Vec<u8>> {
    let (width, height) = EYE_ATLAS_SIZE;
    let size = Vec2::new(width as f32, height as f32);
    let image = image::RgbImage::from_fn(width, height, |x, y| {
        let p = (Vec2::new(x as f32, y as f32) + Vec2::splat(0.5)) / size;
        let cell = (p * 2.0).floor();
        let shape = EyeShape::ALL[(cell.y as usize).min(1) * 2 + (cell.x as usize).min(1)];
        // The iris map's coordinates in this cell, and the iris nearest them.
        let uv = p * 2.0 - cell;
        let (q, radius) = IRISES
            .iter()
            .map(|&(center, radius)| ((uv - center) / radius, radius))
            .min_by(|a, b| a.0.length().total_cmp(&b.0.length()))
            .expect("two irises");
        // A texel of this cell, in the iris's coordinates.
        let edge = (2.0 / size / radius).max_element();
        let color = shape.texel(q, edge);
        image::Rgb(color.to_array().map(|c| unorm8(linear_to_srgb(c.clamp(0.0, 1.0)))))
    });
    png(image)
}

/// The iris behind a heart or a star: deep violet under the lid to a rose below, darker at its rim.
fn iris(q: Vec2) -> Vec3 {
    rim(rgb(62, 40, 96).lerp(rgb(196, 112, 150), smoothstep(-0.9, 0.8, q.y)), q)
}

/// `color`, darker toward the iris's rim.
fn rim(color: Vec3, q: Vec2) -> Vec3 {
    color * (1.0 - 0.45 * smoothstep(0.72, 0.98, q.length()))
}

/// The signed distance from `q` (y down) to a five-pointed star, a point up, its points `outer` from
/// its center and its inner corners `inner`: negative inside.
fn star_distance(q: Vec2, outer: f32, inner: f32) -> f32 {
    let wedge = TAU / 5.0;
    // The angle from up, folded into one half point: from a point (0) to an inner corner (π/5).
    let angle = det::atan2(q.x, -q.y).rem_euclid(wedge);
    let folded = if angle > 0.5 * wedge { wedge - angle } else { angle };
    let length = q.length();
    let p = Vec2::new(length * det::sin(folded), length * det::cos(folded));
    let (point, corner) =
        (Vec2::new(0.0, outer), Vec2::new(inner * det::sin(PI / 5.0), inner * det::cos(PI / 5.0)));
    let along = corner - point;
    let outward = Vec2::new(-along.y, along.x).normalize();
    (p - point).dot(outward)
}

/// About the signed distance from `p` (y down) to the heart `(x² + y² − 1)³ = x² y³` (y up), its lobes
/// up: the implicit function over its gradient's length, which is the distance near the edge, where
/// it matters.
fn heart_distance(p: Vec2) -> f32 {
    let (x, y) = (p.x, -p.y);
    let a = x * x + y * y - 1.0;
    let f = a * a * a - x * x * y * y * y;
    let gradient = Vec2::new(6.0 * x * a * a - 2.0 * x * y * y * y, 6.0 * y * a * a - 3.0 * x * x * y * y);
    f / gradient.length().max(1e-3)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_shape_sits_in_its_cell_where_a_half_scale_bind_reads() {
        assert_eq!(EyeShape::Heart.offset(), [0.0, 0.0]);
        assert_eq!(EyeShape::Star.offset(), [0.5, 0.0]);
        assert_eq!(EyeShape::Spiral.offset(), [0.0, 0.5]);
        assert_eq!(EyeShape::Pinpoint.offset(), [0.5, 0.5]);
        let atlas = image::load_from_memory(&eye_atlas_png().unwrap()).unwrap().to_rgb8();
        assert_eq!(atlas.dimensions(), EYE_ATLAS_SIZE);
        let at = |shape: EyeShape, uv: Vec2| {
            let [scale, offset] = [Vec2::from(EYE_ATLAS_SCALE), Vec2::from(shape.offset())];
            let p = (uv * scale + offset) * Vec2::new(EYE_ATLAS_SIZE.0 as f32, EYE_ATLAS_SIZE.1 as f32);
            atlas.get_pixel(p.x as u32, p.y as u32).0
        };
        for &(center, radius) in &IRISES {
            // The star's heart is near white, its points gold; between them the iris shows.
            let [r, g, b] = at(EyeShape::Star, center);
            assert!(r > 240 && g > 240 && b > 220, "the star's heart: {:?}", [r, g, b]);
            let [r, g, b] = at(EyeShape::Star, center + Vec2::new(0.0, -0.7) * radius);
            assert!(r > 240 && g > 200 && b < 200, "its upper point: {:?}", [r, g, b]);
            let [r, g, b] = at(EyeShape::Star, center + Vec2::new(0.45, -0.62) * radius);
            assert!(r < 200 && g < 160, "the iris between two points: {:?}", [r, g, b]);
            // The heart is pink, the pinpoint's pupil dark on a pale iris.
            let [r, g, b] = at(EyeShape::Heart, center + Vec2::new(0.25, 0.0) * radius);
            assert!(r > 240 && g < 180 && b > 120, "the heart: {:?}", [r, g, b]);
            let [r, g, b] = at(EyeShape::Pinpoint, center);
            assert!(r < 90 && g < 90 && b < 110, "the pupil: {:?}", [r, g, b]);
            let [r, ..] = at(EyeShape::Pinpoint, center + Vec2::new(-0.3, 0.1) * radius);
            assert!(r > 200, "the pale iris round it");
        }
    }
}
