//! Footprints' stamps (M6 V7): a print a foot left on the ground, flat on it where the foot landed, turned the way
//! the foot pointed, drawn by the renderer from one of eight generated shapes ([`stamp_atlas`]) as a hollow in what
//! lies there, never as a stain.
//!
//! - **Its shape is a picture, not a signed distance per pixel:** an R8G8 atlas of [`STAMP_SHAPES`] layers of
//!   [`STAMP_SIDE`]² texels, generated here from signed distances on plain `f32` arithmetic (`+ - * /`, `sqrt`,
//!   `floor`, each IEEE-exact; no transcendental), so every machine makes the same bytes. **R is the depth:** 0
//!   on untouched ground, rising over a short wall at the shape's edge to the sole's floor, with a boot's tread and
//!   a paw's pads as shallower ridges. **G is the rim's lift:** the snow a foot pushed up round its edge, a band just
//!   outside it. Each layer carries its own levels down to 1², each the rounded mean of the four texels above it.
//! - **Its own frame,** as a decal's ([`VfxDecal`](super::VfxDecal)): local +Y the ground's normal, +Z the way
//!   the foot pointed (toe ahead), the layer's texel `(u, v)` at local `(x, z) = ((u − ½) × across, (v − ½) ×
//!   along)` of [`StampShape::size`]. Flat, not projected: on a step's edge it doesn't wrap.
//! - **How it reads** is the renderer's (`vfx_decal.wgsl`'s stamp): it multiplies the ground toward the print's shade
//!   by its depth, and where weather's cover lies there, toward the cover's own cool shade, so a print in snow reads as
//!   a shadowed hollow; it scales the whole pixel by the key light's bend over the depth's slope, so the wall facing
//!   the light is lit and the far one shaded, and lifts the rim a little. [`VfxStamp::depth`] scales all of it: a print
//!   filling back in or fading out grows shallower, its outline staying.

use glam::{Quat, Vec2, Vec3};

/// How many shapes the atlas holds: the zone's `Print::shape` chooses one, 0 to 7.
pub const STAMP_SHAPES: usize = 8;
/// The atlas's side, texels, at its top level.
pub const STAMP_SIDE: u32 = 512;
/// The atlas's levels a layer: 512² down to 1².
pub const STAMP_LEVELS: u32 = 10;
/// Bytes a texel: R the depth, G the rim's lift.
pub const STAMP_TEXEL_BYTES: usize = 2;

/// The eight shapes, in the atlas's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StampShape {
    /// A shod foot: a sole and a heel with a tread across them.
    Boot,
    /// A bare foot: a sole and five toes.
    Bare,
    /// A small animal's paw: a pad and four toes.
    Paw,
    /// A hoof: a crescent open at its back.
    Hoof,
    /// A dragged foot or tail: a furrow along the way it went, deepest at its end.
    Drag,
    /// A slide: a broad, shallow skid with streaks along it.
    Slide,
    /// A spare: a round mark, a staff's or a knee's.
    Disc,
    /// A spare: a ring.
    Ring,
}

impl StampShape {
    /// Every shape, in the atlas's order.
    pub const ALL: [Self; STAMP_SHAPES] =
        [Self::Boot, Self::Bare, Self::Paw, Self::Hoof, Self::Drag, Self::Slide, Self::Disc, Self::Ring];

    /// The shape at atlas layer `layer`, as a print names it: past the last, the first.
    #[must_use]
    pub fn of(layer: u8) -> Self {
        Self::ALL.get(usize::from(layer)).copied().unwrap_or(Self::Boot)
    }

    /// Its atlas layer.
    #[must_use]
    pub fn layer(self) -> u8 {
        self as u8
    }

    /// Its size on the ground, metres: across, and along the way the foot pointed.
    #[must_use]
    pub fn size(self) -> Vec2 {
        match self {
            Self::Boot => Vec2::new(0.14, 0.32),
            Self::Bare => Vec2::new(0.12, 0.27),
            Self::Paw => Vec2::new(0.1, 0.11),
            Self::Hoof => Vec2::new(0.14, 0.15),
            Self::Drag => Vec2::new(0.14, 0.5),
            Self::Slide => Vec2::new(0.2, 0.6),
            Self::Disc => Vec2::new(0.12, 0.12),
            Self::Ring => Vec2::new(0.2, 0.2),
        }
    }
}

/// A print the renderer draws (rule R4), as the footprints' pool left it for the frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VfxStamp {
    /// Whether to read snow as terrain does, with wider patch edges and a softer slope cutoff.
    pub terrain: bool,
    /// Its centre, on the ground.
    pub position: Vec3,
    /// Its local +Y to the ground's normal, its +Z the way the foot pointed.
    pub rotation: Quat,
    /// Across and along, metres ([`StampShape::size`]).
    pub size: Vec2,
    /// Its shape's atlas layer, 0 to [`STAMP_SHAPES`] − 1: past the last, a boot's ([`StampShape::of`]), as the stage
    /// sizes it and the renderer draws it.
    pub shape: u8,
    /// What the print multiplies bare ground by at its deepest, linear RGB, each 0 to 1: the zone's print's shade.
    /// Where cover lies the renderer takes the cover's own instead.
    pub shade: Vec3,
    /// How deep it still reads, 0 to 1: 1 fresh, falling as it fills back in or fades.
    pub depth: f32,
}

/// The depth's wall at a shape's edge, in the shape's units (the half sizes are 1): how far in it takes to reach
/// the floor.
const WALL: f32 = 0.16;
/// The rim's band outside the edge, in the shape's units: where its lift peaks, and how far either side it goes.
const RIM_AT: f32 = 0.07;
const RIM_WIDTH: f32 = 0.07;

/// `x` held to 0..1.
fn unit(x: f32) -> f32 {
    x.clamp(0.0, 1.0)
}

/// Hermite's smooth step from 0 at `from` to 1 at `to`.
fn smooth(from: f32, to: f32, x: f32) -> f32 {
    let t = unit((x - from) / (to - from));
    t * t * (3.0 - 2.0 * t)
}

/// An ellipse's signed distance at `p`, centred at `centre` with half sizes `radii`: exact on its axes and near
/// enough elsewhere for a print's edge.
fn ellipse(p: Vec2, centre: Vec2, radii: Vec2) -> f32 {
    let q = (p - centre) / radii;
    (q.length() - 1.0) * radii.min_element()
}

/// A capsule's signed distance at `p`, from `a` to `b`, `radius` round.
fn capsule(p: Vec2, a: Vec2, b: Vec2, radius: f32) -> f32 {
    let (pa, ba) = (p - a, b - a);
    let h = unit(pa.dot(ba) / ba.dot(ba));
    (pa - ba * h).length() - radius
}

/// A triangle wave of period 1, 0 at whole `x` and 1 half way.
fn wave(x: f32) -> f32 {
    let f = x - x.floor();
    1.0 - (2.0 * f - 1.0).abs()
}

/// A shape at `p` in its square (−1 to 1 across and along, toe at +1): its signed distance, negative inside, and
/// how deep its floor is there, 0 to 1 (its tread or pads).
fn shape_at(shape: StampShape, p: Vec2) -> (f32, f32) {
    match shape {
        StampShape::Boot => {
            let sole = ellipse(p, Vec2::new(0.0, 0.3), Vec2::new(0.78, 0.62));
            let heel = ellipse(p, Vec2::new(0.0, -0.62), Vec2::new(0.62, 0.34));
            let arch = capsule(p, Vec2::new(0.0, -0.55), Vec2::new(0.05, 0.1), 0.5);
            let d = sole.min(heel).min(arch);
            // The tread: bars across, a little shallower between.
            let tread = 0.78 + 0.22 * smooth(0.35, 0.65, wave(p.y * 4.5));
            (d, tread)
        }
        StampShape::Bare => {
            let sole = ellipse(p, Vec2::new(0.06, 0.0), Vec2::new(0.62, 0.68)).min(ellipse(
                p,
                Vec2::new(0.0, -0.5),
                Vec2::new(0.48, 0.4),
            ));
            let toes: [(Vec2, f32); 5] = [
                (Vec2::new(-0.36, 0.8), 0.22),
                (Vec2::new(-0.02, 0.86), 0.16),
                (Vec2::new(0.24, 0.82), 0.14),
                (Vec2::new(0.46, 0.74), 0.12),
                (Vec2::new(0.64, 0.6), 0.11),
            ];
            let toe = toes.iter().fold(f32::MAX, |d, &(at, r)| d.min((p - at).length() - r));
            // The toes press shallower than the ball.
            let floor = if toe < sole { 0.75 } else { 1.0 };
            (sole.min(toe), floor)
        }
        StampShape::Paw => {
            let pad = ellipse(p, Vec2::new(0.0, -0.3), Vec2::new(0.55, 0.42));
            let toes: [Vec2; 4] = [
                Vec2::new(-0.62, 0.28),
                Vec2::new(-0.22, 0.62),
                Vec2::new(0.22, 0.62),
                Vec2::new(0.62, 0.28),
            ];
            let toe = toes.iter().fold(f32::MAX, |d, &at| d.min((p - at).length() - 0.24));
            let floor = if toe < pad { 0.8 } else { 1.0 };
            (pad.min(toe), floor)
        }
        StampShape::Hoof => {
            let r = (p - Vec2::new(0.0, -0.05)).length();
            let ring = (r - 0.82).max(0.48 - r);
            // Open at its back: a cut behind, its corners rounded by the ring's own width.
            let cut = -0.35 - p.y;
            let crescent = ring.max(cut);
            let frog = ellipse(p, Vec2::new(0.0, -0.15), Vec2::new(0.22, 0.4));
            let floor = if frog < crescent { 0.5 } else { 1.0 };
            (crescent.min(frog), floor)
        }
        StampShape::Drag => {
            // Its ends leave room for the rim inside the square, as the slide's do.
            let d =
                capsule(p, Vec2::new(0.0, -0.55), Vec2::new(0.0, 0.43), 0.3 + 0.12 * unit(p.y * 0.5 + 0.5));
            // Deepest where it stopped, at its toe.
            (d, 0.45 + 0.55 * unit(p.y * 0.5 + 0.5))
        }
        StampShape::Slide => {
            let d = capsule(p, Vec2::new(0.0, -0.23), Vec2::new(0.0, 0.23), 0.62);
            let streaks = 0.55 + 0.25 * wave(p.x * 3.5);
            (d, streaks)
        }
        StampShape::Disc => (p.length() - 0.72, 1.0),
        StampShape::Ring => {
            let r = p.length();
            ((r - 0.8).max(0.55 - r), 1.0)
        }
    }
}

/// `shape`'s depth and rim's lift at `p` in its square, each 0 to 1 (the module docs').
#[must_use]
pub fn stamp_at(shape: StampShape, p: Vec2) -> (f32, f32) {
    let (d, floor) = shape_at(shape, p);
    let depth = smooth(0.0, WALL, -d) * floor;
    let rim = unit(1.0 - (d - RIM_AT).abs() / RIM_WIDTH);
    (depth, rim * rim * (3.0 - 2.0 * rim))
}

/// A share 0 to 1 as a byte, rounded.
fn byte(share: f32) -> u8 {
    (unit(share) * 255.0 + 0.5) as u8
}

/// `shape`'s top level, [`STAMP_SIDE`]² texels of R8G8, rows from `v` = 0 (its heel) up: each texel sampled at its
/// centre.
#[must_use]
pub fn stamp_layer(shape: StampShape) -> Vec<u8> {
    let side = STAMP_SIDE as usize;
    let mut texels = Vec::with_capacity(side * side * STAMP_TEXEL_BYTES);
    let scale = 2.0 / STAMP_SIDE as f32;
    for row in 0..side {
        let y = (row as f32 + 0.5) * scale - 1.0;
        for column in 0..side {
            let x = (column as f32 + 0.5) * scale - 1.0;
            let (depth, rim) = stamp_at(shape, Vec2::new(x, y));
            texels.extend([byte(depth), byte(rim)]);
        }
    }
    texels
}

/// The level under `level` (`side`² R8G8 texels): each texel the rounded mean of the four above it.
fn half(level: &[u8], side: usize) -> Vec<u8> {
    let below = (side / 2).max(1);
    let mut texels = Vec::with_capacity(below * below * STAMP_TEXEL_BYTES);
    for row in 0..below {
        for column in 0..below {
            for channel in 0..STAMP_TEXEL_BYTES {
                let at = |r: usize, c: usize| u32::from(level[(r * side + c) * STAMP_TEXEL_BYTES + channel]);
                let (r, c) = (row * 2, column * 2);
                let sum = at(r, c) + at(r, c + 1) + at(r + 1, c) + at(r + 1, c + 1);
                texels.push(((sum + 2) / 4) as u8);
            }
        }
    }
    texels
}

/// `shape`'s levels, [`STAMP_SIDE`]² down to 1², each R8G8 rows from its heel: the top by [`stamp_layer`], each
/// one under it by halving.
#[must_use]
pub fn stamp_levels(shape: StampShape) -> Vec<Vec<u8>> {
    let mut levels = vec![stamp_layer(shape)];
    let mut side = STAMP_SIDE as usize;
    while side > 1 {
        let next = half(levels.last().expect("a level"), side);
        side /= 2;
        levels.push(next);
    }
    levels
}

/// The whole atlas, every shape's levels in [`StampShape::ALL`]'s order: what the renderer uploads once, the first
/// time a frame has a stamp. The same bytes on every machine and every run.
#[must_use]
pub fn stamp_atlas() -> Vec<Vec<Vec<u8>>> {
    StampShape::ALL.iter().map(|&shape| stamp_levels(shape)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// FNV-1a over every byte of every level of every shape.
    fn digest(atlas: &[Vec<Vec<u8>>]) -> u64 {
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        for byte in atlas.iter().flatten().flatten() {
            hash = (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
        }
        hash
    }

    /// The atlas is the same bytes every time it's made, and these bytes: a change to a shape moves the digest,
    /// which a reviewer then sees.
    #[test]
    fn the_atlas_is_the_same_bytes_every_run() {
        let atlas = stamp_atlas();
        assert_eq!(atlas.len(), STAMP_SHAPES);
        for levels in &atlas {
            assert_eq!(levels.len(), STAMP_LEVELS as usize);
            for (level, texels) in levels.iter().enumerate() {
                let side = (STAMP_SIDE >> level) as usize;
                assert_eq!(texels.len(), side * side * STAMP_TEXEL_BYTES);
            }
        }
        assert_eq!(stamp_atlas(), atlas, "made twice, the same bytes");
        assert_eq!(digest(&atlas), 0x1ccd_3221_ea75_3420, "the atlas's digest");
    }

    /// Every shape is a hollow with a rim round it: deep inside, untouched at its square's corners, lifted just
    /// outside its edge; its last level is its mean.
    #[test]
    fn every_shape_is_a_hollow_with_a_rim() {
        let last = STAMP_SIDE as usize - 1;
        for shape in StampShape::ALL {
            let (centre, _) =
                stamp_at(shape, Vec2::new(0.0, if shape == StampShape::Ring { 0.68 } else { 0.0 }));
            assert!(centre > 0.4, "{shape:?} is deep inside: {centre}");
            for corner in [Vec2::new(-0.99, -0.99), Vec2::new(0.99, 0.99), Vec2::new(-0.99, 0.99)] {
                assert_eq!(stamp_at(shape, corner), (0.0, 0.0), "{shape:?} leaves {corner} untouched");
            }
            let layer = stamp_layer(shape);
            assert!(layer.chunks(2).any(|texel| texel[1] == 255), "{shape:?} has a rim");
            // A foot's rim runs a little past its square at the heel and toe; every other shape ends inside, give or
            // take a byte's last step of its rim.
            if !matches!(shape, StampShape::Boot | StampShape::Bare) {
                let cut = layer.chunks(2).enumerate().find(|&(at, texel)| {
                    let (row, column) = (at / (last + 1), at % (last + 1));
                    let edge = row == 0 || row == last || column == 0 || column == last;
                    edge && texel.iter().any(|&byte| byte > 1)
                });
                assert_eq!(cut, None, "{shape:?} is cut off at its square's edge");
            }
            assert_eq!(StampShape::of(shape.layer()), shape);
        }
        assert_eq!(StampShape::of(200), StampShape::Boot);
    }
}
