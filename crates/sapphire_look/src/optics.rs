//! The sky's optics as a frame draws them (M6 V11): the rainbow, the halo, the aurora and the moon's phase,
//! painted the anime way, never simulated.
//!
//! - **The rainbow** ([`Rainbow`], M6 Y2's condition): a primary bow [`PRIMARY_BOW`] about the antisolar
//!   point and a fainter secondary at [`SECONDARY_BOW`], its colors the other way round, the sky between them
//!   darker (Alexander's band) and lighter inside the primary.
//! - **The halo**: a ring [`HALO_RING`] about the brighter of the sun and the moon by its light (the renderer
//!   fades a body's light in as it rises and crosses between them at dawn and dusk), under high thin cloud, by
//!   the weather's `environment.halo` share.
//! - **The aurora**: curtains of light toward +Z (where the shipped days' moon stands) at night, by the weather's
//!   `environment.aurora` share, faded out as the sun rises ([`aurora_at_night`]). It lights nothing.
//! - **The moon's phase** ([`MoonPhase`]): the share of its cycle from full, which the zone's day keys
//!   (`SkyLayers::moon_phase`): its face lit on one side by a painted terminator, the rest faint earthshine.
//!
//! The default draws none of them, and a full moon, so a frame without optics draws through the sky's plain
//! variants.

use glam::Vec3;

use crate::{Rainbow, WeatherEnvironment};

/// The primary bow's radius about the antisolar point, in degrees: its red outer edge.
pub const PRIMARY_BOW: f32 = 42.0;
/// The secondary bow's radius, in degrees: its red inner edge.
pub const SECONDARY_BOW: f32 = 51.0;
/// The halo's radius about its body, in degrees: its bright inner edge.
pub const HALO_RING: f32 = 22.0;
/// The sun's elevations, as a direction's height, over which the aurora fades out as it rises: whole below
/// the first, gone above the second.
pub const AURORA_DAWN: (f32, f32) = (-0.2, -0.05);

/// What the sky's optics draw this frame (see the [module docs](self)). The default draws none.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SkyOptics {
    /// The rainbow's strength and the point its arcs circle.
    pub rainbow: Rainbow,
    /// The halo's strength, 0 to 1.
    pub halo: f32,
    /// The aurora's strength, 0 to 1, already faded by the hour ([`aurora_at_night`]).
    pub aurora: f32,
}

impl SkyOptics {
    /// The optics of a frame whose air allows `rainbow`, under the weather's `environment` shares, with the sun
    /// toward `toward_sun` (a direction toward it). Values that aren't finite draw nothing.
    #[must_use]
    pub fn new(rainbow: Rainbow, environment: WeatherEnvironment, toward_sun: Vec3) -> Self {
        let share = |value: f32| if value.is_finite() { value.clamp(0.0, 1.0) } else { 0.0 };
        let rainbow = if share(rainbow.strength) > 0.0 && rainbow.antisolar.is_normalized() {
            Rainbow { strength: share(rainbow.strength), ..rainbow }
        } else {
            Rainbow::default()
        };
        Self {
            rainbow,
            halo: share(environment.halo),
            aurora: aurora_at_night(share(environment.aurora), toward_sun),
        }
    }

    /// Whether it draws anything.
    #[must_use]
    pub fn any(&self) -> bool {
        self.rainbow.strength > 0.0 || self.halo > 0.0 || self.aurora > 0.0
    }
}

/// The aurora's `share` (0 to 1) as the hour shows it, the sun toward `toward_sun`: whole while the sun is well
/// down, fading out over [`AURORA_DAWN`] as it rises, none by day. With no sun to read, the share as it is.
#[must_use]
pub fn aurora_at_night(share: f32, toward_sun: Vec3) -> f32 {
    let Some(sun) = toward_sun.try_normalize() else { return share };
    let (low, high) = AURORA_DAWN;
    let t = ((sun.y - low) / (high - low)).clamp(0.0, 1.0);
    share * (1.0 - t * t * (3.0 - 2.0 * t))
}

/// The moon's phase (see the [module docs](self)): the share of its cycle from full, 0 to 1, a quarter waning
/// (lit on its left, as the viewer sees it) and three quarters waxing (lit on its right), new at a half.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MoonPhase(pub f32);

impl MoonPhase {
    /// The full moon, which draws its face as it always did.
    pub const FULL: Self = Self(0.0);

    /// Its share of the cycle within 0..1; not finite is full.
    #[must_use]
    pub fn wrapped(self) -> f32 {
        // A tiny negative remainder can round up to the period itself.
        let phase = self.0.rem_euclid(1.0);
        if phase < 1.0 { phase } else { 0.0 }
    }

    /// Whether it is the full moon, which draws through the sky's plain variants.
    #[must_use]
    pub fn is_full(self) -> bool {
        self.wrapped() == 0.0
    }

    /// The sunlight falling on the face, in the face's own frame: x toward the viewer's right, y up, z toward
    /// the viewer. A point on the face whose normal is `n` is lit where `n · light > 0`.
    #[must_use]
    pub fn light(self) -> Vec3 {
        let angle = std::f32::consts::TAU * self.wrapped();
        Vec3::new(-angle.sin(), 0.0, angle.cos())
    }

    /// The share of the face lit, 0 (new) to 1 (full): `(1 + cos)/2` of the angle from full.
    #[must_use]
    pub fn lit(self) -> f32 {
        0.5 * (1.0 + self.light().z)
    }

    /// The phase `t` of the way from `self` to `to`, the short way round the cycle.
    #[must_use]
    pub fn lerp(self, to: Self, t: f32) -> Self {
        let (from, to) = (self.wrapped(), to.wrapped());
        let apart = (to - from + 0.5).rem_euclid(1.0) - 0.5;
        Self(Self(from + apart * t).wrapped())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The aurora is whole at night, gone by day, and fades between; at share 0 it is gone at any hour.
    #[test]
    fn the_aurora_shows_only_at_night() {
        let sun =
            |elevation: f32| Vec3::new(0.0, elevation.to_radians().sin(), -elevation.to_radians().cos());
        assert_eq!(aurora_at_night(0.8, sun(-30.0)), 0.8);
        assert_eq!(aurora_at_night(0.8, sun(10.0)), 0.0);
        assert_eq!(aurora_at_night(0.8, sun(-2.0)), 0.0, "the sun just under the horizon lights the sky");
        let dusk = aurora_at_night(0.8, sun(-7.0));
        assert!(0.0 < dusk && dusk < 0.8, "{dusk}");
        assert_eq!(aurora_at_night(0.0, sun(-30.0)), 0.0);
        let environment = WeatherEnvironment { aurora: 1.0, ..WeatherEnvironment::default() };
        assert_eq!(SkyOptics::new(Rainbow::default(), environment, sun(40.0)), SkyOptics::default());
        assert!(!SkyOptics::default().any());
    }

    /// Values that aren't finite or out of range draw nothing or are held to a share.
    #[test]
    fn bad_values_are_held() {
        let environment = WeatherEnvironment { halo: f32::NAN, aurora: 3.0, ..WeatherEnvironment::default() };
        let bow = Rainbow { strength: f32::INFINITY, antisolar: Vec3::Y };
        let optics = SkyOptics::new(bow, environment, Vec3::NEG_Y);
        assert_eq!((optics.rainbow, optics.halo, optics.aurora), (Rainbow::default(), 0.0, 1.0));
        let unnormalized = Rainbow { strength: 0.5, antisolar: Vec3::new(0.0, 2.0, 0.0) };
        assert_eq!(
            SkyOptics::new(unnormalized, WeatherEnvironment::default(), Vec3::Y).rainbow,
            Rainbow::default()
        );
    }

    /// Full is lit face on; a quarter waning lit on the left, three quarters waxing on the right; new unlit.
    #[test]
    fn the_phases_light_their_sides() {
        assert_eq!(MoonPhase::FULL.light(), Vec3::Z);
        assert!(MoonPhase::FULL.is_full() && MoonPhase(1.0).is_full() && MoonPhase(f32::NAN).is_full());
        assert!(MoonPhase(-1e-8).is_full());
        assert_eq!(MoonPhase(-0.25).wrapped(), 0.75);
        assert_eq!(MoonPhase::FULL.lerp(MoonPhase(0.75), 1e-8), MoonPhase::FULL);
        assert!((MoonPhase(0.25).light() - Vec3::NEG_X).length() < 1e-6);
        assert!((MoonPhase(0.75).light() - Vec3::X).length() < 1e-6);
        assert!(MoonPhase(0.5).lit() < 1e-6 && (MoonPhase::FULL.lit() - 1.0).abs() < 1e-6);
        assert!((MoonPhase(0.25).lit() - 0.5).abs() < 1e-6);
        // Between keys, the short way round.
        let between = MoonPhase(0.9).lerp(MoonPhase(0.1), 0.5);
        assert!(between.wrapped() < 1e-6 || between.wrapped() > 1.0 - 1e-6, "{between:?}");
        assert!((MoonPhase(0.2).lerp(MoonPhase(0.4), 0.5).0 - 0.3).abs() < 1e-6);
    }
}
