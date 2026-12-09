//! The weather on each character (M6 W9): how wet it is, how much snow dusts it and the waterline it stands in,
//! stepped every frame in presentation from what falls on its head and the water at its feet, and handed to the
//! renderer in its drive ([`CharacterWeather`]). Nothing here reads or moves the simulation: a replay is the same
//! bytes with it on or off.
//!
//! - **What falls on it:** the frame's falling layers as drawn (`FramePacket::precipitation`, W6), rain and hail
//!   as water and snow as snow, but snow above freezing as water (the sleet of Y2's accumulation). None while the
//!   shelter about the camera (W6's map) stands over its head: a roof's character dries.
//! - **Wetness** moves toward the rain's density over [`WET_RISE`] seconds while it falls on it, and dries over
//!   [`DRYING`]; **dusting** toward the snow's over [`DUST_RISE`], washed off by rain over [`WET_RISE`] and melting
//!   over [`MELTING`] otherwise. Each is the exact exponential of the time stepped, as the world's shares are
//!   (Y2), so a minute in one step and in sixty land together.
//! - **Frost by the cold (M6 Y7):** in `Cold` and `Freezing` air (the frame's temperature, given only while the
//!   stage's cold characters are on) a character under the open sky gathers frost on the same dusting with no
//!   snow falling at all, toward [`FROST_COLD`] or [`FROST_FREEZING`] over [`FROSTING`]; snow settles over it
//!   toward the snowfall's density as above, twice as fast in freezing air ([`DUST_RISE_FREEZING`]), and in
//!   freezing air nothing melts, sheltered or not. Hoar frost forms on what faces the open sky, so a roof's
//!   character gathers none. The dusting's colour is snow's own, white a little blue, so frost needs no input
//!   of its own.
//! - **The waterline** is a height over its feet: the water's surface over them at once (W2's bodies, the zone's
//!   own), falling back toward it over [`DRAINING`] once it stands shallower or out of the water. The drawn line is
//!   that height over its feet in the world, so legs come out wet and dry from the top down.
//! - **A character first listed** starts where the weather it stands in would have brought it: soaked in a
//!   downpour, dry under a roof.
//!
//! Characters are kept by entity, in a plain field (never a component, which would move the instances' order
//! and with it every breathing glow): one listed no longer is forgotten. Allocates only as more characters are
//! listed than ever before.

use std::collections::HashMap;

use sapphire_assets::AssetId;
use sapphire_ecs::bevy_ecs::entity::Entity;
use sapphire_math::Vec3;
use sapphire_render::{CharacterWeather, ShelterMap};
use sapphire_world::weather::{Precipitation, PrecipitationKind, Temperature};
use sapphire_zone::{ArchivedCookedWaterVolume, CookedWaterVolume, WaterSurface, WaterVolumes};

/// Seconds for a character's wetness to rise 63% of the way to the rain's density while it falls on it.
pub(crate) const WET_RISE: f64 = 6.0;
/// Seconds for a character to dry 63% of the way, sheltered or once the rain stops: faster than the world's
/// surfaces (`sapphire_world::weather::DRYING`'s 180), as clothes on a moving body do.
pub(crate) const DRYING: f64 = 90.0;
/// Seconds for snow to settle 63% of the way to the snowfall's density.
pub(crate) const DUST_RISE: f64 = 20.0;
/// Seconds for a dusting to melt 63% of the way once the snow stops or it's sheltered.
pub(crate) const MELTING: f64 = 120.0;
/// Seconds for snow to settle 63% of the way to the snowfall's density in freezing air (M6 Y7): it doesn't
/// melt as it lands.
pub(crate) const DUST_RISE_FREEZING: f64 = 10.0;
/// Seconds for frost to gather 63% of the way to the cold's floor (M6 Y7): slower than snow settles.
pub(crate) const FROSTING: f64 = 60.0;
/// The dusting a character under the open sky frosts to with no snow falling (M6 Y7): a light rime in freezing
/// air, a trace in the cold.
pub(crate) const FROST_FREEZING: f32 = 0.15;
pub(crate) const FROST_COLD: f32 = 0.06;
/// Seconds for the waterline to fall 63% of the way back toward the water's surface over its feet.
pub(crate) const DRAINING: f64 = 45.0;
/// How near its target a value arrives at it: a share dries to exactly 0, and a character to [`CharacterWeather::DRY`],
/// in about 12 of its times rather than at `f32`'s underflow.
const ARRIVES: f64 = 1e-4;

/// What falls on a character's head this frame, each 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Falling {
    /// Water: rain, hail, and snow above freezing.
    pub rain: f32,
    pub snow: f32,
}

impl Falling {
    /// What `layers` let fall at `temperature` (none known is cold enough to snow): the densities of each kind,
    /// each held to 1. Dust wets and dusts nothing.
    pub(super) fn of(layers: &[Option<Precipitation>], temperature: Option<Temperature>) -> Self {
        let sleet = matches!(temperature, Some(Temperature::Warm | Temperature::Mild));
        let mut falling = Self::default();
        for layer in layers.iter().flatten() {
            let density = if layer.density > 0.0 { layer.density } else { 0.0 };
            match layer.kind {
                PrecipitationKind::Rain | PrecipitationKind::Hail => falling.rain += density,
                PrecipitationKind::Snow if sleet => falling.rain += density,
                PrecipitationKind::Snow => falling.snow += density,
                PrecipitationKind::Dust => {}
            }
        }
        Self { rain: falling.rain.min(1.0), snow: falling.snow.min(1.0) }
    }
}

/// What a character stands in this frame: what falls on it (none under shelter), how deep the water over
/// its feet is, in meters (0 out of it), and the air's temperature (M6 Y7: none with the cold characters off)
/// and whether a roof stands over its head.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Exposure {
    pub falling: Falling,
    pub depth: f32,
    pub temperature: Option<Temperature>,
    pub sheltered: bool,
}

impl Exposure {
    /// The dusting frost brings it to with no snow falling (M6 Y7): the cold's floor under the open sky.
    fn frost(self) -> f32 {
        match self.temperature {
            _ if self.sheltered => 0.0,
            Some(Temperature::Freezing) => FROST_FREEZING,
            Some(Temperature::Cold) => FROST_COLD,
            Some(Temperature::Warm | Temperature::Mild) | None => 0.0,
        }
    }

    /// Whether nothing melts in it: freezing air.
    fn freezing(self) -> bool {
        self.temperature == Some(Temperature::Freezing)
    }
}

/// One character's weather as stepped: its wetness and dusting, 0 to 1, and its waterline's height over its
/// feet, in meters.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Soaked {
    pub wetness: f32,
    pub dusting: f32,
    pub line: f32,
}

impl Soaked {
    /// Where `exposure` would have brought a character long kept in it.
    pub(super) fn settled(exposure: Exposure) -> Self {
        let Exposure { falling, depth, .. } = exposure;
        let dusting = if falling.rain > 0.0 { 0.0 } else { falling.snow.max(exposure.frost()) };
        Self { wetness: falling.rain, dusting, line: depth.max(0.0) }
    }

    /// Where it is `seconds` on, kept in `exposure` all that while: exact, so one step over a minute and sixty
    /// over its seconds agree but for rounding. Each share keeps one target and one time all the way there, so
    /// that holds across the frost's floor too: snow heavier than the floor settles toward the snow, and
    /// lighter snow or none frosts toward the floor.
    pub(super) fn after(self, exposure: Exposure, seconds: f64) -> Self {
        if seconds.is_nan() || seconds <= 0.0 {
            return self;
        }
        let Exposure { falling, depth, .. } = exposure;
        let wetness =
            toward(self.wetness, falling.rain, if falling.rain > self.wetness { WET_RISE } else { DRYING });
        let frost = exposure.frost();
        let dusting = if falling.rain > 0.0 {
            toward(self.dusting, 0.0, WET_RISE)
        } else if falling.snow > self.dusting && falling.snow >= frost {
            toward(
                self.dusting,
                falling.snow,
                if exposure.freezing() { DUST_RISE_FREEZING } else { DUST_RISE },
            )
        } else if frost > self.dusting {
            toward(self.dusting, frost, FROSTING)
        } else if exposure.freezing() {
            Share::at_once(self.dusting)
        } else {
            toward(self.dusting, falling.snow.max(frost), MELTING)
        };
        let depth = depth.max(0.0);
        let line =
            if depth >= self.line { Share::at_once(depth) } else { toward(self.line, depth, DRAINING) };
        Self { wetness: wetness.after(seconds), dusting: dusting.after(seconds), line: line.after(seconds) }
    }

    /// As the renderer draws it, for a character whose feet stand at `feet_y` in the world.
    pub(super) fn drawn(self, feet_y: f32) -> CharacterWeather {
        CharacterWeather {
            wetness: self.wetness,
            dusting: self.dusting,
            waterline: (self.line > 0.0).then_some(feet_y + self.line),
        }
    }
}

/// A value moving toward a target over `tau` seconds (63% of the way), in `f64`.
#[derive(Clone, Copy, Debug)]
struct Share {
    from: f64,
    target: f64,
    tau: f64,
}

fn toward(from: f32, target: f32, tau: f64) -> Share {
    Share { from: f64::from(from), target: f64::from(target), tau }
}

impl Share {
    fn at_once(target: f32) -> Self {
        Self { from: f64::from(target), target: f64::from(target), tau: 0.0 }
    }

    fn after(self, seconds: f64) -> f32 {
        let at = if self.tau > 0.0 {
            self.target + (self.from - self.target) * (-seconds / self.tau).exp()
        } else {
            self.target
        };
        let at = if (at - self.target).abs() < ARRIVES { self.target } else { at };
        at as f32
    }
}

/// A character as last stepped, and the frame it was listed in.
#[derive(Clone, Copy, Debug)]
struct Kept {
    soaked: Soaked,
    frame: u64,
}

/// Every listed character's weather. See the [module docs](self).
#[derive(Default)]
pub(super) struct Soaking {
    characters: HashMap<Entity, Kept>,
    /// The frame being stepped, and its time and the last one's in seconds of the world's clock.
    frame: u64,
    seconds: f64,
    elapsed: f64,
    /// The zone whose water the waterline reads, and its bodies, kept native.
    zone: Option<AssetId>,
    water: Vec<CookedWaterVolume>,
}

impl Soaking {
    /// Forgets every character: weather on characters went off.
    pub(super) fn clear(&mut self) {
        self.characters.clear();
    }

    /// Reads its water from the zone `zone`, whose simulation's bodies are `bodies`, or none without a zone.
    pub(super) fn follow_water(&mut self, zone: Option<(AssetId, &[ArchivedCookedWaterVolume])>) {
        let id = zone.map(|(id, _)| id);
        if self.zone == id {
            return;
        }
        self.zone = id;
        self.water.clear();
        if let Some((_, bodies)) = zone {
            self.water.extend(bodies.iter().map(ArchivedCookedWaterVolume::to_native));
        }
    }

    /// Starts a frame at `seconds` on the world's clock: the time since the last one is what each character
    /// listed in it is stepped by, none on the first frame or one that went back.
    pub(super) fn begin(&mut self, seconds: f64) {
        self.elapsed = if self.frame == 0 { 0.0 } else { (seconds - self.seconds).max(0.0) };
        self.seconds = seconds;
        self.frame += 1;
    }

    /// The weather on `entity`'s character this frame, its head at `head` and its feet at `feet` in the world,
    /// under `falling` in air at `temperature` (none with the cold characters off), the shelter `shelter` and the
    /// water of a zone standing at `-stand`: its last frame's stepped, or where it would have settled if it
    /// wasn't listed then.
    pub(super) fn weather(
        &mut self,
        entity: Entity,
        (head, feet): (Vec3, Vec3),
        (falling, temperature): (Falling, Option<Temperature>),
        shelter: Option<&ShelterMap>,
        stand: Vec3,
    ) -> CharacterWeather {
        let sheltered =
            shelter.and_then(|map| map.height_at(head.x, head.z)).is_some_and(|roof| roof > head.y);
        let falling = if sheltered { Falling::default() } else { falling };
        let exposure = Exposure { falling, depth: self.depth(feet, stand), temperature, sheltered };
        let (frame, elapsed) = (self.frame, self.elapsed);
        let kept = self.characters.entry(entity).or_insert(Kept { soaked: Soaked::settled(exposure), frame });
        if kept.frame != frame {
            kept.soaked = kept.soaked.after(exposure, elapsed);
            kept.frame = frame;
        }
        kept.soaked.drawn(feet.y)
    }

    /// Forgets the characters this frame didn't list.
    pub(super) fn end(&mut self) {
        let frame = self.frame;
        self.characters.retain(|_, kept| kept.frame == frame);
    }

    /// How deep the water over `feet` (in the world) stands, in meters: 0 out of it or on its ice. The bodies
    /// are asked without a floor: the stage holds no collider of its own here, so a point under a body's
    /// surface over its shape is in it (a cellar under a lake's level would count, which no zone has).
    fn depth(&self, feet: Vec3, stand: Vec3) -> f32 {
        if self.water.is_empty() {
            return 0.0;
        }
        let at = feet + stand;
        let volumes = WaterVolumes::over(&self.water, |_: f32, _: f32, _: f32, _: f32| None);
        match volumes.at(at.x, at.y, at.z) {
            Some(sample) if sample.surface == WaterSurface::Liquid => (sample.surface_y - at.y).max(0.0),
            _ => 0.0,
        }
    }

    /// Characters it keeps: the last frame's.
    #[cfg(test)]
    pub(super) fn kept(&self) -> usize {
        self.characters.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RAIN: Falling = Falling { rain: 1.0, snow: 0.0 };
    const SNOW: Falling = Falling { rain: 0.0, snow: 1.0 };
    const OPEN: Exposure = Exposure { falling: RAIN, depth: 0.0, temperature: None, sheltered: false };
    const NOTHING: Exposure = Exposure {
        falling: Falling { rain: 0.0, snow: 0.0 },
        depth: 0.0,
        temperature: None,
        sheltered: false,
    };

    /// `soaked` stepped `steps` times by `seconds` each in `exposure`.
    fn stepped(mut soaked: Soaked, exposure: Exposure, steps: u32, seconds: f64) -> Soaked {
        for _ in 0..steps {
            soaked = soaked.after(exposure, seconds);
        }
        soaked
    }

    #[test]
    fn wetness_rises_under_the_open_sky_and_dries_after() {
        let dry = Soaked::default();
        let wet = dry.after(OPEN, WET_RISE);
        assert!((wet.wetness - (1.0 - (-1.0f32).exp())).abs() < 1e-6, "63% in its rise: {wet:?}");
        // Exact however it's stepped: a minute in one and in sixty.
        let whole = dry.after(OPEN, 60.0);
        let steps = stepped(dry, OPEN, 60, 1.0);
        assert!((whole.wetness - steps.wetness).abs() < 1e-5, "{whole:?} {steps:?}");
        assert_eq!(whole.wetness, 1.0, "arrives");
        // A light rain wets it only so far.
        let light = Exposure { falling: Falling { rain: 0.3, snow: 0.0 }, ..OPEN };
        assert_eq!(dry.after(light, 600.0).wetness, 0.3);
        // It stops: drying, slower than it rose, then dry exactly.
        let drying = whole.after(NOTHING, DRYING);
        assert!((drying.wetness - (-1.0f32).exp()).abs() < 1e-6, "{drying:?}");
        assert_eq!(whole.after(NOTHING, 20.0 * DRYING), Soaked::default());
        // No time, or time going back, moves nothing.
        assert_eq!(whole.after(NOTHING, 0.0), whole);
        assert_eq!(whole.after(NOTHING, -1.0), whole);
    }

    #[test]
    fn snow_dusts_it_rain_washes_it_off_and_it_melts() {
        let dusted = Soaked::default().after(Exposure { falling: SNOW, ..NOTHING }, 10.0 * DUST_RISE);
        assert_eq!((dusted.dusting, dusted.wetness), (1.0, 0.0));
        // Rain washes it as fast as it wets.
        let washed = dusted.after(OPEN, WET_RISE);
        assert!((washed.dusting - (-1.0f32).exp()).abs() < 1e-6, "{washed:?}");
        assert_eq!(
            Soaked::settled(Exposure { falling: Falling { rain: 0.5, snow: 1.0 }, ..NOTHING }).dusting,
            0.0
        );
        // Out of it, it melts slowly.
        let melting = dusted.after(NOTHING, MELTING);
        assert!((melting.dusting - (-1.0f32).exp()).abs() < 1e-6, "{melting:?}");
    }

    #[test]
    fn the_cold_frosts_it_under_the_open_sky_and_freezing_air_melts_nothing() {
        let air = |temperature| Exposure { temperature: Some(temperature), ..NOTHING };
        let (freezing, cold) = (air(Temperature::Freezing), air(Temperature::Cold));
        // With no snow falling, frost gathers toward the cold's floor over its time, exactly however stepped.
        let clean = Soaked::default();
        let rimed = clean.after(freezing, FROSTING);
        let expected = FROST_FREEZING * (1.0 - (-1.0f32).exp());
        assert!((rimed.dusting - expected).abs() < 1e-6, "63% in its time: {rimed:?}");
        let whole = clean.after(freezing, 60.0);
        let steps = stepped(clean, freezing, 60, 1.0);
        assert!((whole.dusting - steps.dusting).abs() < 1e-6, "{whole:?} {steps:?}");
        assert_eq!(clean.after(freezing, 20.0 * FROSTING).dusting, FROST_FREEZING, "arrives");
        assert_eq!(clean.after(cold, 20.0 * FROSTING).dusting, FROST_COLD);
        assert_eq!(Soaked::settled(freezing).dusting, FROST_FREEZING, "first listed in it");
        assert_eq!(Soaked::settled(cold).dusting, FROST_COLD);
        // Above freezing, or with the cold characters off (no temperature given), no frost: W9's as it was.
        for warm in [air(Temperature::Mild), air(Temperature::Warm), NOTHING] {
            assert_eq!(clean.after(warm, 20.0 * FROSTING), clean);
            assert_eq!(Soaked::settled(warm), clean);
        }
        // A roof's character gathers none; freezing air keeps what it has there, the cold melts it to nothing.
        let roofed = |exposure: Exposure| Exposure { sheltered: true, ..exposure };
        assert_eq!(clean.after(roofed(freezing), 20.0 * FROSTING), clean);
        let rimed = clean.after(freezing, 20.0 * FROSTING);
        assert_eq!(rimed.after(roofed(freezing), 20.0 * MELTING), rimed);
        assert_eq!(rimed.after(roofed(cold), 20.0 * MELTING).dusting, 0.0);
        // Snow heavier than the floor settles toward the snow, twice as fast in freezing air, exactly however
        // stepped across the floor it passes; lighter snow frosts toward the floor.
        let snowing =
            |exposure: Exposure, snow| Exposure { falling: Falling { rain: 0.0, snow }, ..exposure };
        let settling = clean.after(snowing(freezing, 1.0), DUST_RISE_FREEZING);
        assert!((settling.dusting - (1.0 - (-1.0f32).exp())).abs() < 1e-6, "{settling:?}");
        let whole = clean.after(snowing(freezing, 0.6), 60.0);
        let steps = stepped(clean, snowing(freezing, 0.6), 600, 0.1);
        assert!((whole.dusting - steps.dusting).abs() < 1e-5, "{whole:?} {steps:?}");
        let light = clean.after(snowing(freezing, 0.05), 20.0 * FROSTING);
        assert_eq!(light.dusting, FROST_FREEZING);
        let cold_settling = clean.after(snowing(cold, 1.0), DUST_RISE);
        assert!((cold_settling.dusting - (1.0 - (-1.0f32).exp())).abs() < 1e-6, "{cold_settling:?}");
        // The snow stops: freezing air holds it all, the cold melts it back to its floor and no further.
        let dusted = clean.after(snowing(freezing, 1.0), 20.0 * DUST_RISE);
        assert_eq!(dusted.after(freezing, 20.0 * MELTING), dusted);
        assert_eq!(dusted.after(cold, 20.0 * MELTING).dusting, FROST_COLD);
        // Rain washes frost off as it washes snow.
        let washed =
            rimed.after(Exposure { temperature: Some(Temperature::Freezing), ..OPEN }, 20.0 * WET_RISE);
        assert_eq!(washed.dusting, 0.0);
    }

    #[test]
    fn snow_above_freezing_falls_as_water_and_dust_wets_nothing() {
        let layer = |kind, density| Some(Precipitation { kind, density, ..Precipitation::default() });
        let snow = [layer(PrecipitationKind::Snow, 0.6), None, None];
        assert_eq!(Falling::of(&snow, Some(Temperature::Cold)), Falling { rain: 0.0, snow: 0.6 });
        assert_eq!(Falling::of(&snow, None), Falling { rain: 0.0, snow: 0.6 });
        assert_eq!(Falling::of(&snow, Some(Temperature::Mild)), Falling { rain: 0.6, snow: 0.0 });
        let storm = [
            layer(PrecipitationKind::Rain, 0.8),
            layer(PrecipitationKind::Hail, 0.5),
            layer(PrecipitationKind::Dust, 1.0),
        ];
        assert_eq!(Falling::of(&storm, None), Falling { rain: 1.0, snow: 0.0 }, "held to 1, dust none");
        assert_eq!(Falling::of(&[None, None, None], None), Falling::default());
    }

    #[test]
    fn the_waterline_rises_at_once_and_drains_back_from_the_top() {
        let wading = Exposure { depth: 0.8, ..NOTHING };
        let waded = Soaked::default().after(wading, 1.0 / 60.0);
        assert_eq!(waded.line, 0.8, "at once");
        assert_eq!(waded.drawn(2.0).waterline, Some(2.8));
        // Out of the water: the line falls back over its time, and goes.
        let out = waded.after(NOTHING, DRAINING);
        assert!((out.line - 0.8 * (-1.0f32).exp()).abs() < 1e-6, "{out:?}");
        assert_eq!(waded.after(NOTHING, 20.0 * DRAINING).drawn(2.0).waterline, None);
        assert_eq!(Soaked::default().drawn(0.0), CharacterWeather::DRY);
    }

    fn shelter_over(height: f32) -> ShelterMap {
        // A 4 × 4 map of 1 m texels from (-2, -2), every texel `height` m.
        let mut map = ShelterMap::open([-2.0, -2.0], 1.0, 4);
        let units = sapphire_zone::shelter::encode_height(Some(f64::from(height)));
        map.heights.iter_mut().for_each(|texel| *texel = units);
        map
    }

    #[test]
    fn a_character_under_a_roof_holds_dry_and_one_in_the_open_soaks() {
        let entity = |index| Entity::from_raw_u32(index).expect("an index");
        let roof = shelter_over(3.0);
        let mut soaking = Soaking::default();
        let (head, feet) = (Vec3::new(0.0, 1.6, 0.0), Vec3::ZERO);
        let tall = (Vec3::new(0.0, 4.0, 0.0), Vec3::new(0.0, 2.5, 0.0));
        soaking.begin(0.0);
        // First listed: settled where it stands, soaked in the open, dry under the roof.
        let under = soaking.weather(entity(1), (head, feet), (RAIN, None), Some(&roof), Vec3::ZERO);
        let open = soaking.weather(entity(2), (head, feet), (RAIN, None), None, Vec3::ZERO);
        // A head above the roof's top is in the open.
        let above = soaking.weather(entity(3), tall, (RAIN, None), Some(&roof), Vec3::ZERO);
        assert_eq!((under.wetness, open.wetness, above.wetness), (0.0, 1.0, 1.0));
        soaking.end();
        // The wet one walks under the roof: it dries over time, never wetter.
        let mut last = 1.0;
        for frame in 1..=30 {
            soaking.begin(f64::from(frame));
            let under = soaking.weather(entity(1), (head, feet), (RAIN, None), Some(&roof), Vec3::ZERO);
            let walked = soaking.weather(entity(2), (head, feet), (RAIN, None), Some(&roof), Vec3::ZERO);
            soaking.end();
            assert_eq!(under.wetness, 0.0, "held dry");
            assert!(walked.wetness < last, "drying at {frame}");
            last = walked.wetness;
        }
        assert!((last - (-30.0 / DRYING as f32).exp()).abs() < 1e-5, "{last}");
        // A frame lists only the first: the others are forgotten.
        soaking.begin(31.0);
        let _ = soaking.weather(entity(1), (head, feet), (RAIN, None), Some(&roof), Vec3::ZERO);
        soaking.end();
        assert_eq!(soaking.kept(), 1);
    }

    #[test]
    fn the_same_frames_give_the_same_weather() {
        let run = || {
            let mut soaking = Soaking::default();
            let mut drawn = Vec::new();
            for frame in 0..200u32 {
                soaking.begin(f64::from(frame) / 60.0);
                let falling = if frame < 120 { RAIN } else { Falling::default() };
                drawn.push(soaking.weather(
                    Entity::from_raw_u32(7).expect("an index"),
                    (Vec3::Y, Vec3::ZERO),
                    (falling, None),
                    None,
                    Vec3::ZERO,
                ));
                soaking.end();
            }
            drawn
        };
        assert_eq!(run(), run());
    }
}
