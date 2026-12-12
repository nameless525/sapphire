//! Wall strokes (M6 G10): vines placed against a steep face, a cliff's or a wall's, rather than on the ground.
//!
//! The rules place on the ground alone ([`super::GroundPoint`] is a point looking up), and a stroke tile (G7)
//! only thins or fills what they place. A vine hangs on a face, so a wall stroke places its own: a brush drawn
//! across a face, `from` and `to`, looking `toward` it, is walked every `spacing` metres, and at each step a
//! cast along `toward` finds the face ([`Face`]). Where the face is at least [`WALL_SLOPE_DEGREES`] from level and
//! turned toward the brush, a vine hangs there, its model's +Z turned out of the face ([`paint`]); flat ground
//! and the face's far side take none. The stroke and its vines are written into the foliage document
//! ([`FoliageDocument::walls`](super::FoliageDocument::walls)) as resolved points, so the cook places them as
//! they were painted, whatever the colliders do after, and an undo of the edit restores the document's bytes.
//!
//! A vine's ID is a hash of its stroke's name and its place in the stroke ([`vine_id`]): its stroke's name is an
//! identity, sharing the space of names the rules and grass have, so no rule's plant can take a vine's ID. The
//! cook adds a stroke's vines to the scatter set of the cell each hangs in, after the rules and the stroke tiles
//! (which leave vines alone), so a wall stroke recooks only what its document's change does.

use bevy_reflect::Reflect;
use sapphire_core::Name;
use sapphire_math::det;
use serde::{Deserialize, Serialize};

use super::place::mix;
use super::{Placed, ScatterInstance};
use crate::document::check_position;

/// How far from level a face must turn, in degrees, for a wall stroke to hang a vine on it: a cliff's or a
/// wall's, never a slope a plant stands on (the rules grow to 45° at most in the shipped documents).
pub const WALL_SLOPE_DEGREES: f32 = 60.0;

/// The most vines one wall stroke places.
pub const MAX_WALL_VINES: usize = 256;

/// The closest two of a stroke's vines may hang, along the stroke, in metres.
pub const MIN_WALL_SPACING: f32 = 0.25;

/// The longest a wall stroke may be, in metres.
pub const MAX_WALL_LENGTH: f32 = 256.0;

/// How far either side of the brush's stroke a cast looks for the face, in metres.
pub const WALL_REACH: f32 = 4.0;

/// Where a cast meets a face: the point, and the face's outward normal (of any length).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FacePoint {
    pub position: [f32; 3],
    pub normal: [f32; 3],
}

/// What a wall stroke hangs vines on: the first face a cast from `from` along `along` (of any length) meets within
/// `reach` metres, or `None`. The editor's is its zone's colliders through the physics' own ray; a test's or a
/// generator's may be any surface. Must be a pure function of its inputs for a stroke to be.
pub trait Face {
    fn cast(&self, from: [f32; 3], along: [f32; 3], reach: f32) -> Option<FacePoint>;
}

impl<F: Fn([f32; 3], [f32; 3], f32) -> Option<FacePoint>> Face for F {
    fn cast(&self, from: [f32; 3], along: [f32; 3], reach: f32) -> Option<FacePoint> {
        self(from, along, reach)
    }
}

/// A wall stroke as the foliage document holds it: a name (an identity), the kind it hangs and the vines it
/// placed, in the order it placed them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct WallStroke {
    pub name: String,
    pub kind: String,
    pub vines: Vec<WallVine>,
}

/// One vine of a wall stroke: where it hangs, in metres in the zone's space, and which way its face looks, as a
/// scatter instance's yaw byte (`yaw · 2π / 256` radians about +Y, its model's +Z turned out of the face).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct WallVine {
    pub position: [f32; 3],
    pub yaw: u8,
}

/// A brush drawn across a face: from `from` to `to`, looking `toward` it (any length: the view's direction, which
/// each cast follows), a vine every `spacing` metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WallBrush {
    pub from: [f32; 3],
    pub to: [f32; 3],
    pub toward: [f32; 3],
    pub spacing: f32,
}

/// Why a wall stroke can't be painted.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum WallError {
    #[error("the brush's {0} isn't finite")]
    NotFinite(&'static str),
    #[error("the brush looks nowhere: `toward` is zero")]
    NoDirection,
    #[error("the spacing is {spacing} m: at least {MIN_WALL_SPACING} m")]
    Spacing { spacing: String },
    #[error("the stroke is {length} m long: at most {MAX_WALL_LENGTH} m")]
    TooLong { length: String },
    #[error("the stroke would place {0} vines: at most {MAX_WALL_VINES}")]
    TooMany(usize),
}

/// The vines `brush` hangs on `face` (see the [module docs](self)): one at each step whose cast meets a face at
/// least [`WALL_SLOPE_DEGREES`] from level, turned toward the brush, in stroke order. None where the stroke met
/// only flat ground or nothing.
pub fn paint(face: &impl Face, brush: &WallBrush) -> Result<Vec<WallVine>, WallError> {
    let WallBrush { from, to, toward, spacing } = *brush;
    for (what, values) in [("from", from), ("to", to), ("toward", toward)] {
        if !values.iter().all(|value| value.is_finite()) {
            return Err(WallError::NotFinite(what));
        }
    }
    if !(spacing.is_finite() && spacing >= MIN_WALL_SPACING) {
        return Err(WallError::Spacing { spacing: spacing.to_string() });
    }
    let reach = (toward[0] * toward[0] + toward[1] * toward[1] + toward[2] * toward[2]).sqrt();
    if reach <= 1e-6 {
        return Err(WallError::NoDirection);
    }
    let along = toward.map(|value| value / reach);
    let span = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    let length = (span[0] * span[0] + span[1] * span[1] + span[2] * span[2]).sqrt();
    if length > MAX_WALL_LENGTH {
        return Err(WallError::TooLong { length: length.to_string() });
    }
    let steps = (length / spacing) as usize + 1;
    if steps > MAX_WALL_VINES {
        return Err(WallError::TooMany(steps));
    }
    let steep = det::cos(WALL_SLOPE_DEGREES.to_radians());
    let mut vines = Vec::new();
    for step in 0..steps {
        let t = if steps == 1 { 0.0 } else { step as f32 * spacing / length };
        let at: [f32; 3] = std::array::from_fn(|i| from[i] + span[i] * t);
        let start: [f32; 3] = std::array::from_fn(|i| at[i] - along[i] * WALL_REACH);
        let Some(hit) = face.cast(start, along, 2.0 * WALL_REACH) else { continue };
        let [nx, ny, nz] = hit.normal;
        let normal = (nx * nx + ny * ny + nz * nz).sqrt();
        if normal.is_nan() || normal <= 0.0 || !hit.position.iter().all(|value| value.is_finite()) {
            continue;
        }
        // Steep enough, neither a floor nor a ceiling (an overhang has no out to turn a vine to), and the side
        // the brush sees.
        if (ny / normal).abs() > steep || nx * along[0] + ny * along[1] + nz * along[2] >= 0.0 {
            continue;
        }
        vines.push(WallVine { position: hit.position, yaw: yaw_byte(nx, nz) });
    }
    Ok(vines)
}

/// How far out of a face, or into it, a vine may hang and still be on it, in metres ([`hangs_on`]).
pub const FACE_TOLERANCE: f32 = 0.25;

/// Whether `vine` still hangs on `face` (M6 G11): a cast into the way its yaw says its face looks out of meets a
/// face [`WALL_SLOPE_DEGREES`] or steeper within [`FACE_TOLERANCE`] of it. A face that moved since the stroke was
/// painted leaves its vines in the air or inside it, where this is false: paint them again.
pub fn hangs_on(face: &impl Face, vine: &WallVine) -> bool {
    let turn = f32::from(vine.yaw) * std::f32::consts::TAU / 256.0;
    let out = [det::sin(turn), 0.0, det::cos(turn)];
    let from: [f32; 3] = std::array::from_fn(|i| vine.position[i] + out[i] * FACE_TOLERANCE);
    let Some(hit) = face.cast(from, out.map(|value| -value), 2.0 * FACE_TOLERANCE) else { return false };
    let [nx, ny, nz] = hit.normal;
    let normal = (nx * nx + ny * ny + nz * nz).sqrt();
    normal > 0.0 && (ny / normal).abs() <= det::cos(WALL_SLOPE_DEGREES.to_radians())
}

/// The yaw byte that turns a model's +Z to the level direction `(x, z)`.
fn yaw_byte(x: f32, z: f32) -> u8 {
    let turns = det::atan2(x, z) / std::f32::consts::TAU;
    ((turns * 256.0).round() as i32).rem_euclid(256) as u8
}

/// Vine `index` of the wall stroke named `name`'s ID: its name's hash and its place, mixed.
#[must_use]
pub fn vine_id(name: &str, index: usize) -> u64 {
    mix(Name::new(name).as_u64() ^ mix(index as u64 ^ 0x7a11_5eed))
}

/// The scale byte a vine of ID `id` takes: a hashed share between 0.85 and 1.15 of its model, so a stroke's vines
/// don't hang alike.
fn scale_byte(id: u64) -> u8 {
    // 0.5 · 4^(byte / 255): bytes 98 to 153 run from 0.85 to 1.15.
    98 + (mix(id ^ 0x5ca1e) % 56) as u8
}

impl WallStroke {
    /// Its vines placed, of the document's kind `kind`.
    pub(crate) fn placed(&self, kind: u32) -> impl Iterator<Item = Placed> + '_ {
        self.vines.iter().enumerate().map(move |(index, vine)| {
            let id = vine_id(&self.name, index);
            let tint = (mix(id ^ 0x7147) & 0xff) as u8;
            let instance = ScatterInstance::new(vine.position, vine.yaw, scale_byte(id), tint, 0);
            Placed { kind, id, instance }
        })
    }

    /// Checks its vines: at most [`MAX_WALL_VINES`], each where the zone may hold it. The name and the kind are
    /// the document's to check.
    pub(crate) fn check_vines(&self) -> Result<(), (String, String)> {
        if self.vines.len() > MAX_WALL_VINES {
            let problem = format!("{} is more than the {MAX_WALL_VINES} a stroke may hold", self.vines.len());
            return Err(("vines".to_owned(), problem));
        }
        for (index, vine) in self.vines.iter().enumerate() {
            check_position(vine.position).map_err(|problem| (format!("vines[{index}].position"), problem))?;
        }
        Ok(())
    }
}
