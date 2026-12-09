//! Darkness and carried light (M6 V3): what lifts a dark fog volume's darkness each frame, and the light the
//! party's lead carries inside one.
//!
//! - **The carried light** (`CarriedLight`): a warm point light on the party's lead, the stage's
//!   [`Scene::character`](crate::Scene::character) (the member on the field, `form_party`'s first until a swap),
//!   at its right hip ([`CARRIED_AT`], in the lead's own frame), placed each presented frame from its presented
//!   transform, never the simulation's (a look-dev turntable's trails by a frame: it's posed in `Extract`, after
//!   the light is placed). It comes on while the lead stands inside a fog volume at least
//!   [`CARRIED_DARKNESS`](sapphire_zone::CARRIED_DARKNESS) dark, fading in and out over [`CARRIED_FADE`] seconds
//!   of the presentation clock, and is a `RenderLight` like any other with `PriorityLight`, so the cap on the
//!   phones' eight lights never drops it. Off, it has no light at all: a frame outside the dark draws as before.
//! - **Flicker** (`Flickering`): a zone light's `flicker` dims its intensity and its lit circle together,
//!   `sapphire_world::fog_volumes::flicker` of the frame's presentation clock and the light's ID.
//! - **Lit circles** (`lit_radius`): how far each light lifts darkness, a presentation value: any light's
//!   [`LIT_SHARE`] of its range, times its flicker and, for a lamp, the night; the carried light's [`CARRIED_LIT`]
//!   (`LitCircle`). The frame's lifts are those that reach a dark volume it draws, the carried light's first,
//!   then the nearest the camera, the tier's count (`sapphire_world::fog_volumes::lifts`). A zone light takes no
//!   component for it, so the lights' archetypes, and the order extraction writes them in, are as before.

use bevy_ecs::prelude::*;
use sapphire_math::Vec3;
use sapphire_render::{LightKind, LocalLight};
use sapphire_world::fog_volumes::LIT_SHARE;
use sapphire_zone::CookedFlicker;

use crate::extract::{PriorityLight, RenderLight};

/// Where the lead carries its light, in its own frame (+Z forward, +X its left): at its right hip, a hand's
/// width out and a little ahead, where a lantern hangs from a belt.
pub const CARRIED_AT: Vec3 = Vec3::new(-0.28, 0.95, 0.12);
/// The carried light's colour: a lantern's warm flame, linear RGB.
pub const CARRIED_COLOR: Vec3 = Vec3::new(1.0, 0.72, 0.42);
/// Its intensity, whole.
pub const CARRIED_INTENSITY: f32 = 2.5;
/// Its range, metres.
pub const CARRIED_RANGE: f32 = 9.0;
/// How far it lifts darkness, metres: its lit circle.
pub const CARRIED_LIT: f32 = 6.0;
/// Seconds of the presentation clock it takes to come on or go out.
pub const CARRIED_FADE: f32 = 0.5;

/// The carried light's lit circle: how far it lifts a dark fog volume's darkness, metres, as far on as it is.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub(crate) struct LitCircle {
    pub radius: f32,
}

/// A zone light that flickers: its steady intensity, its flicker, and the share of both its flicker leaves this
/// frame, which the frame applies over its night's.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub(crate) struct Flickering {
    pub intensity: f32,
    pub flicker: CookedFlicker,
    pub share: f32,
}

impl Flickering {
    pub(crate) fn new(intensity: f32, flicker: CookedFlicker) -> Self {
        Self { intensity, flicker, share: 1.0 }
    }
}

/// How far a light lifts darkness this frame, metres: the carried light's own `circle`, or [`LIT_SHARE`] of `range`
/// times its `flicker`'s share and `night` (a lamp's: how far into the night it is, 1 for any other).
pub(crate) fn lit_radius(
    range: f32,
    circle: Option<&LitCircle>,
    flicker: Option<&Flickering>,
    night: f32,
) -> f32 {
    circle.map_or_else(
        || range * LIT_SHARE * flicker.map_or(1.0, |lit| lit.share) * night,
        |circle| circle.radius,
    )
}

/// The carried light's state between frames.
#[derive(Debug, Default)]
pub(crate) struct CarriedLight {
    /// Its entity, while it has one.
    pub entity: Option<Entity>,
    /// How far on it is, 0 to 1.
    pub on: f32,
    /// The presentation clock at the last frame, which the fade steps by.
    pub seconds: Option<f64>,
    /// Whether darkness is drawn at all (`--darkness`): off, no volume is dark, nothing lifts and nothing is
    /// carried.
    pub off: bool,
}

impl CarriedLight {
    /// Steps the fade toward `inside` (the lead stands in the dark) by the presentation clock's step to `seconds`,
    /// and returns how far on it is. A clock that steps back or jumps restarts the step from it.
    pub(crate) fn step(&mut self, inside: bool, seconds: f64) -> f32 {
        let step = self.seconds.map_or(0.0, |last| (seconds - last).clamp(0.0, 1.0) as f32);
        self.seconds = Some(seconds);
        let toward = if inside && !self.off { 1.0 } else { 0.0 };
        let reach = step / CARRIED_FADE;
        self.on =
            if toward > self.on { (self.on + reach).min(toward) } else { (self.on - reach).max(toward) };
        self.on
    }

    /// The light it casts from `at` while `on` of it is.
    pub(crate) fn light(at: Vec3, on: f32) -> LocalLight {
        LocalLight {
            position: at,
            color: CARRIED_COLOR,
            intensity: CARRIED_INTENSITY * on,
            range: CARRIED_RANGE,
            kind: LightKind::Point,
        }
    }

    /// Writes this frame's light on `world` at `at`, `on` of it: spawned when it first comes on, given back its
    /// light while on, and its light taken away while off, so an unlit lantern is no light the renderer counts.
    pub(crate) fn place(&mut self, world: &mut World, at: Vec3, on: f32) {
        // Its entity, if nothing has despawned it.
        let live = self.entity.filter(|&entity| world.get_entity(entity).is_ok());
        if on <= 0.0 {
            if let Some(entity) = live {
                world.entity_mut(entity).remove::<RenderLight>();
            }
            return;
        }
        let light = RenderLight(Self::light(at, on));
        let circle = LitCircle { radius: CARRIED_LIT * on };
        match live {
            Some(entity) => {
                world.entity_mut(entity).insert((light, circle));
            }
            None => self.entity = Some(world.spawn((light, circle, PriorityLight)).id()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_carried_light_fades_in_and_out_by_the_presentation_clock() {
        let mut carried = CarriedLight::default();
        assert_eq!(carried.step(true, 10.0), 0.0, "the first frame has no step");
        assert!((carried.step(true, 10.25) - 0.5).abs() < 1e-6, "half its fade");
        assert_eq!(carried.step(true, 10.6), 1.0, "whole, and held");
        assert_eq!(carried.step(true, 11.0), 1.0);
        assert!((carried.step(false, 11.1) - 0.8).abs() < 1e-6);
        // A clock that steps back is no step.
        assert!((carried.step(false, 5.0) - 0.8).abs() < 1e-6);
        assert_eq!(carried.step(false, 6.0), 0.0);
        // With darkness off, never on.
        carried.off = true;
        assert_eq!(carried.step(true, 7.0), 0.0);
    }

    #[test]
    fn the_carried_light_is_a_priority_light_while_on_and_no_light_while_out() {
        let mut world = World::new();
        let mut carried = CarriedLight::default();
        carried.place(&mut world, Vec3::ONE, 0.0);
        assert!(carried.entity.is_none(), "an unlit lantern spawns nothing");
        carried.place(&mut world, Vec3::ONE, 0.5);
        let entity = carried.entity.expect("lit");
        assert!(world.get::<PriorityLight>(entity).is_some());
        let light = world.get::<RenderLight>(entity).expect("a light").0;
        assert_eq!((light.position, light.intensity), (Vec3::ONE, CARRIED_INTENSITY * 0.5));
        assert_eq!(world.get::<LitCircle>(entity).unwrap().radius, CARRIED_LIT * 0.5);
        carried.place(&mut world, Vec3::ZERO, 0.0);
        assert!(world.get::<RenderLight>(entity).is_none(), "out, no light the renderer counts");
        carried.place(&mut world, Vec3::ZERO, 1.0);
        assert_eq!(carried.entity, Some(entity), "the same entity lit again");
        assert_eq!(world.get::<RenderLight>(entity).unwrap().0.intensity, CARRIED_INTENSITY);
    }
}
