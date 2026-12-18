//! Floaters (M6 H5): a zone's instances that ride the water, a moored boat rocking, crates and buoys bobbing, lily
//! pads lifting on a passing wave, as presentation alone.
//!
//! An instance marked `floats` is drawn on the water's waves each frame (the stage's `floaters` module): its height
//! is the wave twin's at its anchor, its tilt the waves' slope over its footprint, and on a river it drifts with the
//! current within its tether of where it was placed. It is placed at its waterline over a body's rest surface, as it
//! floats on still water.
//!
//! ```ron
//! instances: [
//!     (id: "4c1e2a07", mesh: "…", at: (12.0, -0.5, 30.0), turn: 30.0, floats: Some((size: 3.0, tether: 1.5))),
//! ],
//! ```
//!
//! - **`size`:** the footprint's side, in metres, from [`MIN_SIZE`] to [`MAX_SIZE`]: a hull of [`FOOTPRINT_SIZE`]
//!   or more samples the waves at its bow and stern and either beam and rides their mean, so it lags waves shorter
//!   than itself; anything smaller rides the waves at its anchor.
//! - **`tether`:** how far it may drift from its anchor with a river's current, in metres, 0 (the default: it holds
//!   its place) to [`MAX_TETHER`].
//!
//! **Presentation only:** floaters cook into [`ZonePresentation::floaters`](crate::ZonePresentation), by their
//! instance's index, which no digest reads, so marking one moves no replay. A floater's colliders, if it names any,
//! stay where the simulation put them. Its place's bounds grow by [`Floats::reach`], so its cell holds it wherever
//! the waves and the current take it.

use bevy_reflect::Reflect;
use serde::{Deserialize, Serialize};

use crate::cooked::ArchivedZonePresentation;
use crate::document::ZoneError;
use crate::grid::Bounds;

/// The smallest footprint a floater may have, in metres.
pub const MIN_SIZE: f32 = 0.05;
/// The largest footprint a floater may have, in metres: a small boat's, not a ship's.
pub const MAX_SIZE: f32 = 32.0;
/// The footprint from which a floater samples the waves at its bow and stern and either beam, in metres.
pub const FOOTPRINT_SIZE: f32 = 2.0;
/// The longest tether, in metres.
pub const MAX_TETHER: f32 = 16.0;
/// The most a water surface rises or falls from rest, in metres: four waves of 0.35 m, the most any wave set holds
/// (`sapphire_look::water`'s `MAX_WAVES` and `MAX_AMPLITUDE`), and a fifth's worth for a coast's swash (M6 H2:
/// where the sea breaks, the sea's own waves give way to a breaker by its share, which is the train's amplitude, at
/// most one wave's, shoaled to at most 0.54 m, and the waterline's band rises by the train's amplitude again, so
/// the sum stays under the open sea's 1.4 m plus that 0.35 m). A test holds it to the waves' constants; a coast
/// model rising further must raise it, which moves every zone with floaters' cooked bounds.
pub const MAX_RISE: f32 = 1.75;
/// The most a floater tilts from upright, in degrees: its place's bounds grow by its turn through this.
pub const MAX_TILT_DEGREES: f32 = 30.0;
/// Unit-circle chord through [`MAX_TILT_DEGREES`], twice the sine of half that angle rounded up.
const MAX_TILT_CHORD: f32 = 0.517_638_15;
/// The most floaters a zone may hold.
pub const MAX_FLOATERS: usize = 4096;

/// How an instance floats (see the [module docs](self)).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct Floats {
    /// The footprint's side, in metres, [`MIN_SIZE`] to [`MAX_SIZE`].
    pub size: f32,
    /// How far it may drift from its anchor with a river's current, in metres, 0 to [`MAX_TETHER`].
    #[serde(default, skip_serializing_if = "is_zero")]
    pub tether: f32,
}

#[allow(clippy::trivially_copy_pass_by_ref, reason = "serde's `skip_serializing_if` passes a reference")]
fn is_zero(value: &f32) -> bool {
    *value == 0.0
}

impl Floats {
    /// Whether its values are ones a floater may have, or what's wrong, by the field at fault.
    pub(crate) fn check(self) -> Result<(), (&'static str, String)> {
        if !(self.size.is_finite() && (MIN_SIZE..=MAX_SIZE).contains(&self.size)) {
            return Err(("size", format!("{} isn't from {MIN_SIZE} to {MAX_SIZE} m", self.size)));
        }
        if !(self.tether.is_finite() && (0.0..=MAX_TETHER).contains(&self.tether)) {
            return Err(("tether", format!("{} isn't from 0 to {MAX_TETHER} m", self.tether)));
        }
        Ok(())
    }

    /// `bounds` (an instance's, in the zone's space) grown to hold it wherever it floats: by its tether across, by
    /// [`MAX_RISE`] and its tether up and down (a river's rest surface where it drifts to lies within its tether of
    /// its anchor's: a drift down a fall stops at the lip), and on every axis by what a turn of
    /// [`MAX_TILT_DEGREES`] about its anchor can move a corner. Only the four operations and a square root, so it's
    /// the same on every machine.
    #[must_use]
    pub fn reach(self, bounds: Bounds, anchor: [f32; 3]) -> Bounds {
        let [x, y, z] = std::array::from_fn(|axis| {
            (bounds.max[axis] - anchor[axis]).abs().max((bounds.min[axis] - anchor[axis]).abs())
        });
        let tilt = (x * x + y * y + z * z).sqrt() * MAX_TILT_CHORD;
        let grow = [self.tether + tilt, MAX_RISE + self.tether + tilt, self.tether + tilt];
        Bounds {
            min: std::array::from_fn(|axis| bounds.min[axis] - grow[axis]),
            max: std::array::from_fn(|axis| bounds.max[axis] + grow[axis]),
        }
    }
}

/// A floater, cooked: the instance that floats, by its index in [`ZonePresentation::instances`](crate::ZonePresentation),
/// and how.
#[derive(Clone, Copy, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedFloater {
    pub instance: u32,
    pub size: f32,
    pub tether: f32,
}

impl CookedFloater {
    #[must_use]
    pub fn floats(&self) -> Floats {
        Floats { size: self.size, tether: self.tether }
    }
}

impl ArchivedCookedFloater {
    #[must_use]
    pub fn to_native(&self) -> CookedFloater {
        CookedFloater {
            instance: self.instance.to_native(),
            size: self.size.to_native(),
            tether: self.tether.to_native(),
        }
    }
}

impl ArchivedZonePresentation {
    /// How the instance at `instance` (its index in [`ZonePresentation::instances`](crate::ZonePresentation))
    /// floats, if it does.
    #[must_use]
    pub fn floats(&self, instance: usize) -> Option<Floats> {
        let floaters = self.floaters.as_slice();
        let at =
            floaters.binary_search_by_key(&instance, |floater| floater.instance.to_native() as usize).ok()?;
        Some(floaters[at].to_native().floats())
    }
}

/// What a cooked zone's floaters must be: at most [`MAX_FLOATERS`], each naming an instance there is, by ascending
/// instance, with values [`Floats`] allows.
pub(crate) fn validate(presentation: &ArchivedZonePresentation) -> Result<(), ZoneError> {
    let floaters = presentation.floaters.as_slice();
    if floaters.len() > MAX_FLOATERS {
        let problem = format!("{} are more than the {MAX_FLOATERS} a zone may hold", floaters.len());
        return Err(ZoneError::invalid("floaters", problem));
    }
    let instances = presentation.instances.len();
    let mut previous = None;
    for floater in floaters {
        let floater = floater.to_native();
        let index = floater.instance as usize;
        let invalid = |problem: String| ZoneError::invalid(format!("floater of instance {index}"), problem);
        if index >= instances {
            return Err(invalid(format!("the zone has {instances} instances")));
        }
        if previous.is_some_and(|previous| previous >= index) {
            return Err(invalid("out of order".to_owned()));
        }
        previous = Some(index);
        floater.floats().check().map_err(|(field, problem)| invalid(format!("its `{field}`: {problem}")))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A floater's place grows by its tether across, the waves' rise and its tether up and down (a river's fall
    /// over its drift), and its tilt's reach on every axis; one that holds its place grows by the rise and the tilt
    /// alone.
    #[test]
    fn a_floaters_reach_holds_its_drift_rise_and_tilt() {
        let crate_box = Bounds { min: [-0.5, -0.5, -0.5], max: [0.5, 0.5, 0.5] };
        let tilt = 0.75f32.sqrt() * MAX_TILT_CHORD;
        let held = Floats { size: 1.0, tether: 0.0 }.reach(crate_box, [0.0; 3]);
        assert_eq!(held.min, [-0.5 - tilt, -0.5 - (MAX_RISE + tilt), -0.5 - tilt]);
        assert_eq!(held.max, [0.5 + tilt, 0.5 + (MAX_RISE + tilt), 0.5 + tilt]);
        let drifting = Floats { size: 1.0, tether: 4.0 }.reach(crate_box, [0.0; 3]);
        assert_eq!(drifting.max[0], 0.5 + (4.0 + tilt));
        assert_eq!(drifting.max[1], 0.5 + (MAX_RISE + 4.0 + tilt), "a river's fall over its drift");
        assert_eq!(drifting.min[1], -0.5 - (MAX_RISE + 4.0 + tilt));
    }

    #[test]
    fn a_buoy_turns_about_its_waterline() {
        use sapphire_math::{Vec3, det};
        let anchor = Vec3::new(32.0, 1.0, 2.0);
        let bounds = Bounds { min: [31.75, 0.9, 1.75], max: [32.25, 3.9, 2.25] };
        let floats = Floats { size: 0.5, tether: 1.0 };
        let reach = floats.reach(bounds, anchor.to_array());
        let angle = MAX_TILT_DEGREES.to_radians();
        assert!(MAX_TILT_CHORD >= 2.0 * det::sin(angle * 0.5));
        for index in 0..8 {
            let corner = Vec3::from_array(std::array::from_fn(|axis| {
                if index & (1 << axis) == 0 { bounds.min[axis] } else { bounds.max[axis] }
            }));
            for turn in [angle, -angle] {
                let tilt = det::quat_from_rotation_z(turn);
                let turned = anchor + det::quat_rotate(tilt, corner - anchor);
                for axis in 0..3 {
                    let motion = floats.tether + if axis == 1 { MAX_RISE } else { 0.0 };
                    assert!(turned[axis] - motion >= reach.min[axis]);
                    assert!(turned[axis] + motion <= reach.max[axis]);
                }
            }
        }
    }

    /// What a floater may be: a size from a few centimetres to a small boat's, a tether from none to 16 m.
    #[test]
    fn floats_out_of_range_are_refused_by_field() {
        assert_eq!(Floats { size: 3.0, tether: 1.5 }.check(), Ok(()));
        for (floats, field) in [
            (Floats { size: 0.0, tether: 0.0 }, "size"),
            (Floats { size: f32::NAN, tether: 0.0 }, "size"),
            (Floats { size: 40.0, tether: 0.0 }, "size"),
            (Floats { size: 1.0, tether: -1.0 }, "tether"),
            (Floats { size: 1.0, tether: f32::INFINITY }, "tether"),
        ] {
            assert_eq!(floats.check().map_err(|(field, _)| field), Err(field), "{floats:?}");
        }
    }
}
