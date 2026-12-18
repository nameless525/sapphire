//! A light's beam (M6 V10): a soft cone of light hanging in the air along it, as a lamp's under its lantern or a
//! window's falling into a room, which the renderer draws on every tier, the nearest and brightest in a tier's cap
//! of slots of view.
//!
//! A beam is an optional part of a zone's [`Light`](crate::Light), cooked with it:
//!
//! ```ron
//! lights: [
//!     (id: "4b1d0c7e", position: (12.0, 3.2, -4.0), color: (1.0, 0.72, 0.42), intensity: 4.0, range: 8.0, at_night: true,
//!      shape: Spot(direction: (0.0, -1.0, 0.0), inner_degrees: 18.0, outer_degrees: 32.0),
//!      beam: Some((length: 3.0, radius: 0.12, softness: 0.6))),
//! ],
//! ```
//!
//! - **Its cone** follows its light: a spot's direction and outer angle, and straight down at [`POINT_DEGREES`] from
//!   a point light. It starts `radius` metres across at the light (a lantern's glass, a window's opening) and reaches
//!   `length` metres, at most the light's range, so a beam never reaches past what its light lights. A spot wider
//!   than [`MAX_DEGREES`] has no cone that reads as one, and is refused.
//! - **Its light** is its light's colour and intensity, as time of day lights the lamp (`at_night`), times its
//!   `strength`; its `softness` says how far in from the cone's edge it fades, 0 a hard edge, 1 soft from the axis.
//! - **At most [`MAX_BEAMS`] a zone,** whatever its layers add.
//!
//! **Presentation only:** beams cook into [`ZonePresentation::beams`](crate::ZonePresentation), by the cooked light
//! each goes with, which no digest reads, so a beam moves no replay. A bad cone is refused by its field, never a
//! panic, in the document and in the archive alike.

use bevy_reflect::Reflect;
use serde::{Deserialize, Serialize};

use crate::cooked::ArchivedZonePresentation;
use crate::document::{ZoneError, check_finite};

/// The most beams a zone may hold, its layers' too.
pub const MAX_BEAMS: usize = 32;
/// The widest spot a beam may follow, in degrees of half angle.
pub const MAX_DEGREES: f32 = 75.0;
/// A point light's beam's half angle, in degrees: straight down from the light.
pub const POINT_DEGREES: f32 = 30.0;
/// The most a beam's `strength` may be.
pub const MAX_STRENGTH: f32 = 8.0;

fn unit_strength() -> f32 {
    1.0
}

fn is_unit(value: &f32) -> bool {
    *value == 1.0
}

/// A light's beam (see the [module docs](self)).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct LightBeam {
    /// How far it reaches from the light, in metres: above 0, at most the light's range.
    pub length: f32,
    /// How wide it is at the light, in metres: 0 for a point, at most its length.
    #[serde(default)]
    pub radius: f32,
    /// How far in from its edge it fades, from 0 (a hard edge) to 1 (soft from the axis).
    pub softness: f32,
    /// Its light over its light's: above 0, at most [`MAX_STRENGTH`]; 1 when left out.
    #[serde(default = "unit_strength", skip_serializing_if = "is_unit")]
    pub strength: f32,
}

impl Default for LightBeam {
    /// What an editor's "add a beam" starts as: three metres, soft, from a lantern's width.
    fn default() -> Self {
        Self { length: 3.0, radius: 0.1, softness: 0.6, strength: 1.0 }
    }
}

impl LightBeam {
    /// Checks it against its light's `range` and its cone's half angle (`degrees`), naming the field inside it.
    pub(crate) fn check(&self, range: f32, degrees: f32) -> Result<(), (&'static str, String)> {
        check_beam(self.length, self.radius, self.softness, self.strength, range)?;
        if !(degrees.is_finite() && degrees > 0.0 && degrees <= MAX_DEGREES) {
            return Err((
                "shape",
                format!(
                    "its spot's outer angle {degrees}° must be above 0° and at most {MAX_DEGREES}° for a beam"
                ),
            ));
        }
        Ok(())
    }

    /// Its cooked form, going with cooked light `light`.
    pub(crate) fn cooked(&self, light: u32) -> CookedBeam {
        CookedBeam {
            light,
            length: self.length,
            radius: self.radius,
            softness: self.softness,
            strength: self.strength,
        }
    }
}

/// The checks a beam's values take, the document's and the archive's alike: the field and what's wrong with it.
fn check_beam(
    length: f32,
    radius: f32,
    softness: f32,
    strength: f32,
    range: f32,
) -> Result<(), (&'static str, String)> {
    let finite = |field, value| check_finite(value).map_err(|problem| (field, problem));
    finite("length", length)?;
    finite("radius", radius)?;
    finite("softness", softness)?;
    finite("strength", strength)?;
    if !(length > 0.0 && length <= range) {
        return Err((
            "length",
            format!("{length} m must be above 0 and at most its light's range, {range} m"),
        ));
    }
    if !(0.0..=length).contains(&radius) {
        return Err(("radius", format!("{radius} m must be from 0 to its length, {length} m")));
    }
    if !(0.0..=1.0).contains(&softness) {
        return Err(("softness", format!("{softness} must be from 0 to 1")));
    }
    if !(strength > 0.0 && strength <= MAX_STRENGTH) {
        return Err(("strength", format!("{strength} must be above 0 and at most {MAX_STRENGTH}")));
    }
    Ok(())
}

/// A light's beam, cooked: which of the presentation's lights it goes with, by index.
#[derive(Clone, Copy, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedBeam {
    /// Its light's index in [`ZonePresentation::lights`](crate::ZonePresentation).
    pub light: u32,
    pub length: f32,
    pub radius: f32,
    pub softness: f32,
    pub strength: f32,
}

impl ArchivedZonePresentation {
    /// The beam that goes with cooked light `light`, if it has one.
    pub fn beam_of(&self, light: usize) -> Option<&ArchivedCookedBeam> {
        let light = u32::try_from(light).ok()?;
        let at = self.beams.binary_search_by_key(&light, |beam| beam.light.to_native()).ok()?;
        self.beams.get(at)
    }

    /// Checks the beams: at most [`MAX_BEAMS`], each going with a light that is there, by ascending light, one a
    /// light, each within its light's range and cone.
    pub(crate) fn validate_beams(&self) -> Result<(), ZoneError> {
        if self.beams.len() > MAX_BEAMS {
            return Err(ZoneError::invalid(
                "beams",
                format!("{} is more than {MAX_BEAMS}", self.beams.len()),
            ));
        }
        let mut last = None;
        for (index, beam) in self.beams.iter().enumerate() {
            let field = |name: &str| format!("beams[{index}].{name}");
            let light = beam.light.to_native();
            if last.is_some_and(|last| light <= last) {
                return Err(ZoneError::invalid(
                    field("light"),
                    "beams must go by ascending light, one a light",
                ));
            }
            last = Some(light);
            let Some(cooked) = self.lights.get(light as usize) else {
                return Err(ZoneError::invalid(field("light"), format!("no light {light}")));
            };
            let range = cooked.range.to_native();
            let (length, radius) = (beam.length.to_native(), beam.radius.to_native());
            let (softness, strength) = (beam.softness.to_native(), beam.strength.to_native());
            check_beam(length, radius, softness, strength, range)
                .map_err(|(name, problem)| ZoneError::invalid(field(name), problem))?;
            let degrees = cooked.beam_degrees();
            if !(degrees > 0.0 && degrees <= MAX_DEGREES) {
                return Err(ZoneError::invalid(
                    field("light"),
                    format!("its light's cone is {degrees}° across"),
                ));
            }
        }
        Ok(())
    }
}
