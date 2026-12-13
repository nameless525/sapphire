//! The sky's optics (M6 V11; the [`sky`](super) module's layer 8): the rainbow, the halo, the aurora and the moon's
//! phase, folded into the sky's uniforms from the frame's [`SkyOptics`](crate::SkyOptics) and the day's
//! [`MoonPhase`](crate::MoonPhase).
//!
//! - **The rainbow** about the antisolar point the weather's condition gives
//!   ([`Rainbow`](crate::Rainbow)), at its strength.
//! - **The halo** about the brighter of the sun and the moon above the horizon, in the body's own color at a
//!   share of its light ([`HALO_LIGHT`], at most [`HALO_MOST`]), the moon's by the share of its face lit, at a
//!   strength scaled by how far it leads the other: a sun's halo pale and bright, a moon's faint, a new moon's
//!   none, and at dawn and dusk one fading out as the other fades in. The light rings, not the disc: a disc
//!   the material sizes 0 still rings by its light.
//! - **The aurora** at its strength, its curtains and rays drifting on the presentation clock, reduced in `f64`
//!   to one turn of their noise's period so they never jump; as many bands as the tier draws
//!   ([`SkySettings::aurora_bands`]): none draws nothing.
//! - **The moon's phase**: the sunlight on its face, in the face's own frame, while its disc shows above the
//!   horizon; a moon that isn't full also dims its glow by the share of it lit. A full moon sets nothing, so its
//!   face and glow draw as they always did.
//!
//! A frame draws through the optics' variants while any of these is on ([`draws`]).

use glam::Vec3;

use super::{SkySettings, SkyUniforms, drift, unit};
use crate::{FramePacket, SkyDisc};

/// The most bands of curtains the aurora draws.
pub(crate) const MAX_AURORA_BANDS: u32 = 3;
/// How fast the aurora's curtains wander along themselves, and its rays shimmer along them, in turns of
/// their noise's period a second (64 cells: `sky.wgsl`'s `AURORA_PERIOD`): a cell in about 21 s and 2 s.
pub(crate) const AURORA_DRIFT: f32 = 1.0 / (64.0 * 21.0);
pub(crate) const AURORA_SHIMMER: f32 = 1.0 / (64.0 * 2.0);
/// The halo's light as a share of its body's: the body's color times its intensity times this, at most
/// [`HALO_MOST`] a channel.
pub(crate) const HALO_LIGHT: f32 = 0.02;
pub(crate) const HALO_MOST: f32 = 0.2;
/// The height (a direction's) over which a body's light reaches the halo as it rises: about 3°, so a ring
/// never pops on or off at the horizon.
pub(crate) const HALO_RISE: f32 = 0.05;

/// How far below the horizon (in a direction's height) beyond its radius and edge the moon's disc may still
/// draw a pixel: the face's phase is set from there.
pub(crate) const PHASE_MARGIN: f32 = 0.01;

/// Folds `packet`'s optics and the day's moon phase into `uniforms`, the same on every tier: how many of the
/// aurora's bands a tier draws is `SKY_AURORA_BANDS` (M6 Z3, pillar 15). Values that aren't finite draw nothing.
pub(crate) fn apply(uniforms: &mut SkyUniforms, packet: &FramePacket) {
    let optics = &packet.sky_optics;
    let bow = optics.rainbow;
    // `try_normalize` refuses a point that isn't finite.
    if let Some(antisolar) = bow.antisolar.try_normalize().filter(|_| unit(bow.strength) > 0.0) {
        uniforms.rainbow = antisolar.extend(unit(bow.strength)).to_array();
    }
    let (sun, moon) = (Vec3::from_slice(&uniforms.sun), Vec3::from_slice(&uniforms.moon));
    let phase = packet.sky_layers.moon_phase;
    let halo = unit(optics.halo);
    // Each body's light reaches the halo by its color and intensity, the moon's by the share of its face lit,
    // fading in over its first [`HALO_RISE`] of height, whatever size the material draws its disc. The brighter
    // rings, as strongly as it leads the other: at dawn and dusk one ring fades out as the other fades in.
    let light = |toward: Vec3, disc: &SkyDisc, lit: f32| {
        let rise = (toward.y / HALO_RISE).clamp(0.0, 1.0);
        let light = disc.color.max(Vec3::ZERO) * (disc.intensity.max(0.0) * lit * rise * HALO_LIGHT);
        if light.is_finite() { light } else { Vec3::ZERO }
    };
    let sun_light = light(sun, &packet.sky_layers.sun, 1.0);
    let moon_light = light(moon, &packet.sky_layers.moon, phase.lit());
    let (toward, ring, other) = if sun_light.max_element() >= moon_light.max_element() {
        (sun, sun_light, moon_light)
    } else {
        (moon, moon_light, sun_light)
    };
    let (lead, trail) = (ring.max_element(), other.max_element());
    let strength = if lead > 0.0 { halo * (lead - trail) / lead } else { 0.0 };
    if strength > 0.0 {
        uniforms.halo = toward.extend(strength).to_array();
        uniforms.halo_color = ring.min(Vec3::splat(HALO_MOST)).extend(0.0).to_array();
    }
    let aurora = unit(optics.aurora);
    if aurora > 0.0 {
        let seconds = packet.time_seconds;
        uniforms.aurora = [aurora, drift(AURORA_DRIFT, seconds), drift(AURORA_SHIMMER, seconds), 0.0];
    }
    if !phase.is_full() {
        // Its glow is the lit part's, wherever it stands; its face takes the optics' variants only while its
        // disc draws and stands (some of it) above the horizon, which cuts it.
        let lit = phase.lit();
        for channel in &mut uniforms.moon_glow[..3] {
            *channel *= lit;
        }
        // Any of the drawn disc: its radius, its soft edge and a margin of pixels, as `disc_cover` and the
        // horizon's `above` reach.
        let radius = uniforms.moon[3];
        if radius > 0.0 && moon.y + radius + uniforms.moon_disc[3] + PHASE_MARGIN > 0.0 {
            uniforms.moon_phase = phase.light().extend(1.0).to_array();
        }
    }
}

/// Whether `uniforms` draw any optic, and so through the optics' variants.
pub(crate) fn draws(uniforms: &SkyUniforms, settings: SkySettings) -> bool {
    uniforms.rainbow[3] > 0.0
        || uniforms.halo[3] > 0.0
        || (uniforms.aurora[0] > 0.0 && settings.aurora_bands > 0)
        || uniforms.moon_phase[3] > 0.0
}

#[cfg(test)]
mod tests {
    use sapphire_assets::material::SkyMaterial;
    use sapphire_assets::texture::Swizzle;

    use super::*;
    use crate::{MoonPhase, Rainbow, SkyOptics};

    fn uniforms(packet: &FramePacket) -> SkyUniforms {
        let params =
            SkyMaterial::default().gpu_params(&[Swizzle::IDENTITY; SkyMaterial::TEXTURE_SLOTS.len()]);
        SkyUniforms::new(packet, &params)
    }

    /// Whether `uniforms` take the optics' variants on the default tier.
    fn shows(uniforms: &SkyUniforms) -> bool {
        draws(uniforms, SkySettings::default())
    }

    fn lit(color: Vec3, intensity: f32) -> SkyDisc {
        SkyDisc { color, intensity, glow: Vec3::splat(0.3), glow_radius: 0.2 }
    }

    /// The default frame, and a full moon, set no optic: the plain variants, the face and glow as before.
    #[test]
    fn a_frame_without_optics_sets_none() {
        let mut packet = FramePacket::default();
        packet.celestial.moon.direction = Vec3::new(0.0, -0.5, 1.0).normalize();
        packet.sky_layers.moon = lit(Vec3::ONE, 2.0);
        let plain = uniforms(&packet);
        assert!(!shows(&plain));
        packet.sky_layers.moon_phase = MoonPhase::FULL;
        assert_eq!(uniforms(&packet), plain);
    }

    /// A phase lights the face from its side and dims the glow by the share lit; the halo rings the sun while it
    /// leads the moon, by how far, and the moon once the sun sets; the aurora draws its tier's bands, none on a tier with none.
    #[test]
    fn each_optic_reaches_its_lanes() {
        let mut packet = FramePacket::default();
        packet.celestial.sun.direction = Vec3::new(0.0, -0.3, -1.0).normalize();
        packet.celestial.moon.direction = Vec3::new(0.0, -0.5, 1.0).normalize();
        packet.sky_layers.sun = lit(Vec3::new(1.0, 0.9, 0.8), 30.0);
        packet.sky_layers.moon = lit(Vec3::ONE, 2.0);
        packet.sky_layers.moon_phase = MoonPhase(0.75);
        packet.sky_optics = SkyOptics { halo: 0.5, aurora: 0.7, ..SkyOptics::default() };
        let drawn = uniforms(&packet);
        assert!(shows(&drawn));
        assert!(
            (Vec3::from_slice(&drawn.moon_phase) - Vec3::X).length() < 1e-6 && drawn.moon_phase[3] == 1.0
        );
        assert!((drawn.moon_glow[0] - 0.15).abs() < 1e-6, "half lit, half the glow");
        assert!(
            (drawn.halo[3] - 0.5 * (0.6 - 0.02) / 0.6).abs() < 1e-6,
            "led by the sun's 0.6 over the moon's 0.02"
        );
        assert!(
            (Vec3::from_slice(&drawn.halo) - Vec3::new(0.0, 0.3, 1.0).normalize()).length() < 1e-6,
            "the sun's"
        );
        assert_eq!(drawn.halo_color[..3], [0.2, 0.2, 0.2], "the sun's light, held");
        assert_eq!(drawn.aurora[0], 0.7);
        assert_eq!(drawn.aurora[3], 0.0, "the bands are the tier's constant, never the uniform's");
        packet.celestial.sun.direction = -packet.celestial.sun.direction;
        let night = uniforms(&packet);
        assert!((Vec3::from_slice(&night.halo) - Vec3::new(0.0, 0.5, -1.0).normalize()).length() < 1e-6);
        assert!((night.halo_color[0] - 0.02).abs() < 1e-6, "the moon's, faint, by the half of it lit");
        let low = SkySettings { aurora_bands: 0, ..SkySettings::default() };
        let aurora_only = SkyUniforms { aurora: drawn.aurora, ..bytemuck::Zeroable::zeroed() };
        assert!(
            draws(&aurora_only, SkySettings::default()) && !draws(&aurora_only, low),
            "none on a tier with none"
        );
        // A rainbow at its strength about its point; a bad point draws none.
        packet.sky_optics.rainbow = Rainbow { strength: 0.6, antisolar: Vec3::new(0.0, 0.0, -2.0) };
        assert_eq!(uniforms(&packet).rainbow, [0.0, 0.0, -1.0, 0.6]);
        packet.sky_optics.rainbow.antisolar = Vec3::NAN;
        assert_eq!(uniforms(&packet).rainbow, [0.0; 4]);
    }

    /// The halo rings the body whose light reaches it: a sun keyed dark just above the horizon gives way to the
    /// moon, whose ring is as bright as the share of its face lit, and a new moon rings nothing. The light rings,
    /// not the drawn disc: a moon the material sizes 0 still rings.
    #[test]
    fn the_halo_rings_the_body_with_light_by_the_moons_lit_share() {
        let mut packet = FramePacket::default();
        packet.celestial.sun.direction = Vec3::new(0.0, -0.05, -1.0).normalize();
        packet.celestial.moon.direction = Vec3::new(0.0, -0.5, 1.0).normalize();
        packet.sky_layers.sun = lit(Vec3::new(1.0, 0.6, 0.3), 0.0);
        packet.sky_layers.moon = lit(Vec3::ONE, 2.0);
        packet.sky_optics = SkyOptics { halo: 0.5, ..SkyOptics::default() };
        let moon = Vec3::new(0.0, 0.5, -1.0).normalize();
        let full = uniforms(&packet);
        assert!(
            (Vec3::from_slice(&full.halo) - moon).length() < 1e-6,
            "the dark sun's gives way to the moon's"
        );
        assert!((full.halo_color[0] - 0.04).abs() < 1e-6, "a full moon's whole light");
        let mut params =
            SkyMaterial::default().gpu_params(&[Swizzle::IDENTITY; SkyMaterial::TEXTURE_SLOTS.len()]);
        params.discs[2] = 0.0;
        let sized_0 = SkyUniforms::new(&packet, &params);
        assert!(
            sized_0.moon[3] == 0.0 && sized_0.halo == full.halo,
            "a disc sized 0 still rings by its light"
        );
        for (phase, lit) in [(0.25, 0.5), (0.4, MoonPhase(0.4).lit())] {
            packet.sky_layers.moon_phase = MoonPhase(phase);
            let ringed = uniforms(&packet);
            assert!((ringed.halo_color[0] - 0.04 * lit).abs() < 1e-6, "{phase}: by the share lit");
            assert_eq!(ringed.halo[3], 0.5);
        }
        packet.sky_layers.moon_phase = MoonPhase(0.5);
        let new = uniforms(&packet);
        assert_eq!((new.halo, new.halo_color), ([0.0; 4], [0.0; 4]), "a new moon rings nothing");
        // A sun with its light rings again.
        packet.sky_layers.sun.intensity = 30.0;
        let sun = Vec3::new(0.0, 0.05, 1.0).normalize();
        assert!((Vec3::from_slice(&uniforms(&packet).halo) - sun).length() < 1e-6);
    }

    /// The moon's phase takes the optics' variants only while its disc shows above the horizon; below it the glow
    /// still dims by the share lit, and a day with a phase keyed draws the plain variants.
    #[test]
    fn the_phase_lane_waits_for_the_moon_to_rise() {
        let mut packet = FramePacket::default();
        packet.celestial.moon.direction = Vec3::new(0.0, 0.5, 1.0).normalize();
        packet.sky_layers.moon = lit(Vec3::ONE, 2.0);
        packet.sky_layers.moon_phase = MoonPhase(0.25);
        let set = uniforms(&packet);
        assert_eq!(set.moon_phase, [0.0; 4]);
        assert!((set.moon_glow[0] - 0.15).abs() < 1e-6, "half lit, half the glow");
        assert!(!shows(&set), "the plain variants");
        // Its disc's top just above the horizon shows its phase.
        let radius = set.moon[3];
        assert!(radius > 0.0);
        packet.celestial.moon.direction = Vec3::new(0.0, (radius * 0.5).sin(), 1.0).normalize();
        assert!(shows(&uniforms(&packet)));
        // Its soft edge's fringe, the disc's center below the horizon by its radius and a quarter of its edge.
        let edge = set.moon_disc[3];
        assert!(edge > 0.0);
        let below = |depth: f32| Vec3::new(0.0, depth.sin(), 1.0).normalize();
        packet.celestial.moon.direction = below(radius + 0.25 * edge);
        assert!(uniforms(&packet).moon_phase[3] > 0.0, "its fringe takes the phase");
        packet.celestial.moon.direction = below(radius + edge + 2.0 * PHASE_MARGIN);
        assert!(!shows(&uniforms(&packet)), "wholly under the horizon");
        packet.celestial.moon.direction = below(-radius * 0.5);
        packet.sky_layers.moon.intensity = 0.0;
        assert!(!shows(&uniforms(&packet)), "a dark moon shows no face");
    }

    /// Which body a frame's halo rings, if any.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Rings {
        Sun,
        Moon,
        Neither,
    }

    /// At dawn and dusk the shipped day's sun and moon are both up: under a halo, the moon rings at the window's
    /// night end and the sun at its day end, one ring fading out as the other fades in, no frame's ring (its light
    /// times its strength) stepping by more than a sliver of a moon's. Around the moonrise under a leading sun
    /// (18:40 to 18:50, a second a step), the moon's light fades in over [`HALO_RISE`]: without it the sun's ring
    /// would step as the moon clears the horizon.
    #[test]
    fn the_halo_crosses_between_bodies_at_dawn_and_dusk_without_a_step() {
        let day =
            sapphire_tod::TodTimeline::from_ron(include_str!("../../../sapphire_world/default_day.ron"))
                .expect("the shipped day");
        let ring = |hours: f32| {
            let look = day.evaluate(hours);
            let packet = FramePacket {
                celestial: look.celestial(),
                sky_layers: look.sky_layers(),
                sky_optics: SkyOptics { halo: 1.0, ..SkyOptics::default() },
                ..FramePacket::default()
            };
            let drawn = uniforms(&packet);
            let toward = Vec3::from_slice(&drawn.halo);
            let about =
                |light: &sapphire_look::DirectionalLight| toward.dot(-light.direction.normalize()) > 0.999;
            let rings = if drawn.halo[3] <= 0.0 {
                Rings::Neither
            } else if about(&packet.celestial.sun) {
                Rings::Sun
            } else if about(&packet.celestial.moon) {
                Rings::Moon
            } else {
                Rings::Neither
            };
            (Vec3::from_slice(&drawn.halo_color) * drawn.halo[3], rings)
        };
        let (six_seconds, a_second) = (1.0 / 600.0, 1.0 / 3600.0);
        let windows = [
            (5.0_f32, 5.0 + 2.0 / 3.0, six_seconds, Some((Rings::Moon, Rings::Sun))),
            (19.5, 20.0 + 1.0 / 6.0, six_seconds, Some((Rings::Sun, Rings::Moon))),
            (18.0 + 2.0 / 3.0, 18.0 + 5.0 / 6.0, a_second, None),
        ];
        for (from, to, step, ends) in windows {
            let steps = ((to - from) / step).round() as usize;
            let rings: Vec<(Vec3, Rings)> = (0..=steps).map(|i| ring(from + i as f32 * step)).collect();
            if let Some((first, last)) = ends {
                let (start, end) = (rings[0].1, rings[steps].1);
                assert_eq!((start, end), (first, last), "{from}: the ring passes from one body to the other");
            }
            for (i, pair) in rings.windows(2).enumerate() {
                let jump = (pair[1].0 - pair[0].0).abs().max_element();
                assert!(jump < 0.002, "{from} + {i} steps: the ring steps by {jump}");
            }
        }
    }
}
