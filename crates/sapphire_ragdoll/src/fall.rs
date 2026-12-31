//! How a defeat throws a body as it falls (M6 A11): a `DeathFall` document, the numbers a defeating blow
//! turns into a ragdoll's throw. Presentation's only, so no replay takes them.

use std::sync::OnceLock;

use bevy_reflect::TypePath;
use sapphire_body_pose::HitTaken;
use sapphire_math::det::quat_rotate;
use sapphire_math::{Mat4, Vec3};
use sapphire_pose_formats::graph::v2::Side;
use sapphire_reflect::Versioned;
use sapphire_serialize::DocumentError;
use serde::{Deserialize, Serialize};

use crate::maths::frame_of;

/// The shipped numbers (see [`DeathFall::shipped`]).
const SHIPPED: &str = include_str!("../default_death_fall.ron");

/// The most a throw's speed or spin may be, metres or radians a second: past the solver's own holds
/// (12 m/s, 30 rad/s) a number says nothing more.
const MOST: f32 = 12.0;

/// What a defeating blow does to the body it fells, by the blow's weight (light, medium and heavy, as
/// [`HitTaken::weight`] orders them): a `DeathFall` document, version 1. The throw adds to the pose's own
/// motion as the fall starts.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, TypePath)]
#[type_path = "sapphire::anim"]
#[serde(deny_unknown_fields)]
pub struct DeathFall {
    /// Speed along the blow's push, across the ground, in metres a second.
    pub push: [f32; 3],
    /// Speed up, in metres a second.
    pub lift: [f32; 3],
    /// Spin tipping the body over the way the blow pushes, in radians a second, about the axis across the
    /// push.
    pub tip: [f32; 3],
    /// Spin about the up axis for a blow from the left or the right, turning the body away from it, in
    /// radians a second.
    pub twist: f32,
}

impl Versioned for DeathFall {
    /// 1: M6 A11.
    const VERSION: u32 = 1;
}

/// A death fall document that can't be used.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum DeathFallError {
    #[error(transparent)]
    Document(#[from] DocumentError),
    #[error("{field}: {value} is outside 0 to {MOST}")]
    OutOfRange { field: &'static str, value: f32 },
}

/// How a ragdoll starts moving: a blow's velocity and spin, in the world's space.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RagdollThrow {
    pub velocity: Vec3,
    pub spin: Vec3,
}

impl DeathFall {
    /// Sapphire's numbers (`default_death_fall.ron` beside this crate's manifest), compiled in.
    #[must_use]
    pub fn shipped() -> &'static Self {
        static PARSED: OnceLock<DeathFall> = OnceLock::new();
        PARSED.get_or_init(|| Self::from_ron(SHIPPED).expect("this module's tests read the shipped numbers"))
    }

    /// Reads a death fall document and checks it.
    pub fn from_ron(text: &str) -> Result<Self, DeathFallError> {
        let fall: Self = sapphire_serialize::from_ron(text)?;
        fall.check()?;
        Ok(fall)
    }

    /// Every number finite and from 0 to 12 (m/s or rad/s).
    pub fn check(&self) -> Result<(), DeathFallError> {
        let fields = [("push", &self.push[..]), ("lift", &self.lift[..]), ("tip", &self.tip[..])];
        let twist = ("twist", std::slice::from_ref(&self.twist));
        for (field, values) in fields.into_iter().chain([twist]) {
            if let Some(&value) = values.iter().find(|value| !(0.0..=MOST).contains(*value)) {
                return Err(DeathFallError::OutOfRange { field, value });
            }
        }
        Ok(())
    }

    /// The throw `hit` gives a body standing at `world_from_model` (facing its +Z, its left +X) as it falls:
    /// along the blow's push, turned into the world, and up, by its weight; tipped over the way it pushes;
    /// turned away from a blow from either side. A fall with no blow known (`None`) is a light one from in
    /// front. Allocates nothing.
    #[must_use]
    pub fn throw(&self, hit: Option<&HitTaken>, world_from_model: &Mat4) -> RagdollThrow {
        let (push, weight, side) = match hit {
            Some(hit) => (Vec3::new(hit.push.x, 0.0, hit.push.y), usize::from(hit.weight.min(2)), hit.side),
            None => (Vec3::NEG_Z, 0, Side::Front),
        };
        let (along, twist) = blow_in_world(push, side, world_from_model, self.twist);
        RagdollThrow {
            velocity: along * self.push[weight] + Vec3::Y * self.lift[weight],
            spin: Vec3::Y.cross(along) * self.tip[weight] + Vec3::Y * twist,
        }
    }
}

/// A blow's push (in the model's space, facing its +Z, its left +X) turned into the world at
/// `world_from_model` and laid flat, as a unit direction (zero for no push), and `twist` turning away from a
/// blow from either side (rad/s about up): what a death fall's throw and a powered reaction's strike share.
pub(crate) fn blow_in_world(push: Vec3, side: Side, world_from_model: &Mat4, twist: f32) -> (Vec3, f32) {
    let across = quat_rotate(frame_of(world_from_model).rotation, push);
    let across = Vec3::new(across.x, 0.0, across.z);
    let length = across.length();
    let along = if length > 1e-6 { across / length } else { Vec3::ZERO };
    let twist = match side {
        Side::Left => -twist,
        Side::Right => twist,
        Side::Front | Side::Behind => 0.0,
    };
    (along, twist)
}

#[cfg(test)]
mod tests {
    use sapphire_math::Vec2;
    use sapphire_math::det::quat_from_rotation_y;

    use super::*;

    #[test]
    fn the_shipped_numbers_read_and_check() {
        let fall = DeathFall::shipped();
        assert!(fall.check().is_ok());
        assert!(
            fall.push[0] < fall.push[1] && fall.push[1] < fall.push[2],
            "heavier throws further: {fall:?}"
        );
        let text = SHIPPED.replacen("twist: ", "twist: 4", 1);
        assert!(matches!(DeathFall::from_ron(&text), Err(DeathFallError::OutOfRange { field: "twist", .. })));
        let unknown = SHIPPED.replacen("twist:", "spin: 1.0,\n        twist:", 1);
        assert!(DeathFall::from_ron(&unknown).is_err(), "an unknown field is refused");
    }

    /// A heavy blow from in front of a body turned a quarter about up throws it back along its own −Z in the
    /// world, tipping it over backwards; one from its left turns it away, to its right.
    #[test]
    fn a_throw_follows_the_blow_into_the_world() {
        let fall = DeathFall::shipped();
        let facing_x =
            Mat4::from_rotation_translation(quat_from_rotation_y(std::f32::consts::FRAC_PI_2), Vec3::ONE);
        let front = HitTaken::new(Vec2::new(0.0, 1.0), None, 2, 0.0).expect("a hit");
        let throw = fall.throw(Some(&front), &facing_x);
        // Facing +X, so pushed toward −X.
        assert!((throw.velocity - Vec3::new(-fall.push[2], fall.lift[2], 0.0)).length() < 1e-5, "{throw:?}");
        // The head (+Y) goes the way of the push: spin × up points along −X.
        assert!(throw.spin.cross(Vec3::Y).x < 0.0, "{throw:?}");
        assert!(throw.spin.y.abs() < 1e-6);
        let left = HitTaken::new(Vec2::new(1.0, 0.0), None, 0, 0.0).expect("a hit");
        assert_eq!(fall.throw(Some(&left), &Mat4::IDENTITY).spin.y, -fall.twist);
        let right = HitTaken::new(Vec2::new(-1.0, 0.0), None, 0, 0.0).expect("a hit");
        assert_eq!(fall.throw(Some(&right), &Mat4::IDENTITY).spin.y, fall.twist);
        // A scaled body throws the same: the throw is in metres, not the model's units.
        let scaled = facing_x * Mat4::from_scale(Vec3::splat(1.3));
        assert!((fall.throw(Some(&front), &scaled).velocity - throw.velocity).length() < 1e-5);
        let unknown = fall.throw(None, &Mat4::IDENTITY);
        assert_eq!(unknown.velocity, Vec3::new(0.0, fall.lift[0], -fall.push[0]));
    }
}
