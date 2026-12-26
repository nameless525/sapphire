//! A zone's fog volumes as a frame draws them (M6 V2): the world places each by the zone's one shape
//! ([`VolumeShape`], m6-plan §3, "One volume shape") and chooses a frame's nearest the camera, the renderer's tier's
//! count of them, for the frame packet's `fog_volumes` (`sapphire_look::fog::FogVolume`, whose module has the
//! model the renderer draws).
//!
//! **Which a frame takes:** the nearest by the distance from the camera to each shape, 0 inside it, so the camera's
//! own volume comes first; equal distances go to the earlier, the zone's ascending ID. At the tier's cap each
//! chosen volume fades by its gap to the first left out, over [`FADE_DISTANCE`] or the distance to the first
//! excluded volume if nearer. Volumes containing the camera retain their full density. None farther than [`CUT_DISTANCE`]
//! is taken, and one fades out over the last [`CUT_FADE`] before it, so a frame anywhere else in a large zone
//! pays for none, and a volume that comes into range does so from nothing. The weather's fog density
//! (`WeatherEnvironment::fog_density`) scales every density.
//!
//! **Darkness** (M6 V3): a dark volume's light is lifted by the frame's lights near it (`sapphire_look::fog`'s
//! "Darkness"). [`lifts`] chooses them: those whose lit circle reaches a dark volume the frame draws, the carried
//! light's first, then the nearest the camera, the tier's count of them. A zone's light lifts out to
//! [`LIT_SHARE`] of its range, a presentation value the flicker ([`flicker`]) scales as it scales the light's
//! intensity; [`darkness_at`] says how dark the air is where the party's lead stands, which the stage lights its
//! carried light by.

use sapphire_look::{FogLift, FogVolume, FogVolumeShape};
use sapphire_math::Vec3;
use sapphire_zone::CookedFogVolume;

use crate::tod::VolumeShape;

/// Maximum width of the fade band just inside the first excluded volume's distance, in metres.
pub const FADE_DISTANCE: f32 = 8.0;

/// The farthest from the camera to its shape a volume is taken, in metres: past the distance at which a local
/// mist reads apart from the height fog it stands in, and past the far end of a valley seen from its rim.
pub const CUT_DISTANCE: f32 = 400.0;

/// Metres before [`CUT_DISTANCE`] over which a volume fades out, as the camera walks away from it.
pub const CUT_FADE: f32 = 48.0;

/// The share of a zone light's range out to which it lifts a dark volume's darkness (M6 V3): its lit circle, where
/// its light still reads against the dark, short of where it fades to nothing.
pub const LIT_SHARE: f32 = 0.6;

/// One of a zone's fog volumes, placed: its shape, which the world measures from, and the volume the renderer
/// draws.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacedFogVolume {
    pub shape: VolumeShape,
    pub volume: FogVolume,
}

impl PlacedFogVolume {
    /// A zone's cooked volume, in the zone's space, its yaw from degrees to radians.
    #[must_use]
    pub fn from_zone(cooked: &CookedFogVolume) -> Self {
        let shape = VolumeShape::from_zone(cooked.position, cooked.shape);
        let (center, drawn, yaw) = match shape {
            VolumeShape::Sphere { center, radius } => {
                (center, FogVolumeShape::Ellipsoid { radii: Vec3::splat(radius) }, 0.0)
            }
            VolumeShape::Ellipsoid { center, radii, yaw } => {
                (center, FogVolumeShape::Ellipsoid { radii }, yaw)
            }
            VolumeShape::Box { center, half_extents, yaw } => {
                (center, FogVolumeShape::Box { half_extents }, yaw)
            }
        };
        let volume = FogVolume {
            center,
            shape: drawn,
            yaw,
            density: cooked.density,
            color: cooked.color.map(Vec3::from),
            falloff: cooked.falloff,
            edge: cooked.edge,
            darkness: cooked.darkness,
        };
        Self { shape, volume }
    }
}

/// The darkest of `volumes`, the frame's drawn, that holds `at`, 0 where none does: how dark the air is where the
/// party's lead stands. As for [`lifts`], only a drawn volume with darkness and density counts, so a frame that
/// draws no volume (fog off, a tier's or a sandbox's count of none) or one the weather thins to nothing is dark
/// nowhere.
#[must_use]
pub fn darkness_at(volumes: &[FogVolume], at: Vec3) -> f32 {
    volumes
        .iter()
        .filter(|volume| {
            volume.darkness > 0.0 && volume.density > 0.0 && drawn_shape(volume).distance(at) <= 0.0
        })
        .fold(0.0, |darkest, volume| darkest.max(volume.darkness))
}

/// A drawn volume's shape, as the world measures from.
fn drawn_shape(volume: &FogVolume) -> VolumeShape {
    let (center, yaw) = (volume.center, volume.yaw);
    match volume.shape {
        FogVolumeShape::Ellipsoid { radii } => VolumeShape::Ellipsoid { center, radii, yaw },
        FogVolumeShape::Box { half_extents } => VolumeShape::Box { center, half_extents, yaw },
    }
}

/// The candidates [`lifts`] sorts, kept between frames: whether each is not carried, its distance, its index and
/// its lift.
pub type LiftScratch = Vec<(bool, f32, usize, FogLift)>;

/// Writes into `out` (cleared first) the lifts of `lights` (each a lit circle and whether it is the carried light)
/// whose circles reach a dark one of `volumes`, the frame's drawn: the carried ones first, then the nearest `eye`
/// by the distance to its circle, `count` in all; equal distances go to the earlier. None where no drawn volume is
/// dark. `scratch` holds the candidates between frames.
pub fn lifts(
    lights: impl IntoIterator<Item = (FogLift, bool)>,
    (volumes, eye, count): (&[FogVolume], Vec3, usize),
    (out, scratch): (&mut Vec<FogLift>, &mut LiftScratch),
) {
    out.clear();
    scratch.clear();
    if count == 0 || !volumes.iter().any(|volume| volume.darkness > 0.0 && volume.density > 0.0) {
        return;
    }
    // A dark volume's reach: the sphere around its shape, an ellipsoid's largest radius or a box's corner.
    let reaches = |lift: &FogLift| {
        volumes.iter().filter(|volume| volume.darkness > 0.0 && volume.density > 0.0).any(|volume| {
            let bound = match volume.shape {
                FogVolumeShape::Box { half_extents } => half_extents.length(),
                FogVolumeShape::Ellipsoid { radii } => radii.max_element(),
            };
            lift.position.distance(volume.center) < bound + lift.radius
        })
    };
    let candidates =
        lights.into_iter().enumerate().filter(|(_, (lift, _))| lift.radius > 0.0 && reaches(lift));
    scratch.extend(candidates.map(|(index, (lift, carried))| {
        (!carried, (lift.position.distance(eye) - lift.radius).max(0.0), index, lift)
    }));
    scratch.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)));
    out.extend(scratch.iter().take(count).map(|&(.., lift)| lift));
}

/// A flickering light's share of its intensity and its lit radius at `seconds` of the presentation clock (M6 V3,
/// a zone light's `flicker`): from `1 − amplitude` to 1, a value noise that changes `rate` times a second, eased
/// between, its phase `seed` (the light's ID's). A pure function of its arguments on integer hashes, so it repeats
/// at the same clock whatever the frame rate, on any machine.
#[must_use]
pub fn flicker(amplitude: f32, rate: f32, seed: u32, seconds: f64) -> f32 {
    let at = seconds * f64::from(rate);
    if !at.is_finite() {
        return 1.0;
    }
    let step = at.floor();
    let within = (at - step) as f32;
    // Two's complement wraps a step past `u32`'s range: every 136 years at the most rate.
    let step = step as i64 as u32;
    let noise = |step: u32| (mix(seed ^ mix(step)) >> 8) as f32 / (1 << 24) as f32;
    let (from, to) = (noise(step), noise(step.wrapping_add(1)));
    let eased = within * within * (3.0 - 2.0 * within);
    1.0 - amplitude.clamp(0.0, 1.0) * (from + (to - from) * eased)
}

/// A 32-bit integer hash (lowbias32).
fn mix(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

/// Writes into `out` (cleared first) the `count` of `placed` nearest `eye` within [`CUT_DISTANCE`], the nearest
/// first, each density times `density` (the weather's), the near-tied and the far faded as the [module docs](self)
/// say. `scratch` holds the distances between frames, so a frame allocates nothing once it has grown.
pub fn choose(
    placed: &[PlacedFogVolume],
    eye: Vec3,
    count: usize,
    density: f32,
    (out, scratch): (&mut Vec<FogVolume>, &mut Vec<(f32, usize)>),
) {
    out.clear();
    scratch.clear();
    let density = if density.is_finite() { density.max(0.0) } else { 1.0 };
    if count == 0 || density == 0.0 {
        return;
    }
    scratch.extend(placed.iter().enumerate().map(|(index, placed)| (placed.shape.distance(eye), index)));
    scratch.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let taken = count.min(scratch.len());
    for &(distance, index) in &scratch[..taken] {
        // Sorted nearest first, so none after this one is in range either.
        if distance >= CUT_DISTANCE {
            break;
        }
        let mut fade = ((CUT_DISTANCE - distance) / CUT_FADE).min(1.0);
        if let Some(&(next, _)) = scratch.get(taken)
            && next > 0.0
        {
            fade = fade.min((next - distance) / next.min(FADE_DISTANCE));
        }
        let volume = placed[index].volume;
        out.push(FogVolume { density: volume.density * density * fade, ..volume });
    }
}

#[cfg(test)]
mod tests {
    use sapphire_zone::ZoneShape;

    use super::*;

    /// `flicker(0.4, 8.0, 0x5eed, 1.5)`'s bits.
    const FLICKER_PIN: u32 = 1_059_375_095;

    fn placed(name: &str, x: f32, shape: ZoneShape) -> PlacedFogVolume {
        PlacedFogVolume::from_zone(&CookedFogVolume {
            id: 0,
            name: name.to_owned(),
            position: [x, 0.0, 0.0],
            shape,
            density: 0.1,
            color: None,
            falloff: 0.2,
            edge: 1.0,
            darkness: 0.0,
        })
    }

    #[test]
    fn a_zones_shape_places_the_drawn_volume() {
        let turned = placed("turned", 3.0, ZoneShape::Box { half_extents: [4.0, 2.0, 1.0], yaw: 90.0 });
        assert_eq!(turned.volume.center, Vec3::new(3.0, 0.0, 0.0));
        assert_eq!(turned.volume.shape, FogVolumeShape::Box { half_extents: Vec3::new(4.0, 2.0, 1.0) });
        assert!((turned.volume.yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
        // The drawn volume holds a point exactly where the world's shape does: along the turned box's long side.
        let inside = Vec3::new(3.0, 0.0, -3.5);
        assert_eq!(turned.shape.distance(inside), 0.0);
        assert!(turned.volume.depth(inside - Vec3::X * 0.5, Vec3::X, 1.0) > 0.0);
        let ball = placed("ball", 0.0, ZoneShape::Sphere { radius: 5.0 });
        assert_eq!(ball.volume.shape, FogVolumeShape::Ellipsoid { radii: Vec3::splat(5.0) });
    }

    #[test]
    fn a_frame_takes_the_nearest_and_fades_the_last_in() {
        let sphere = ZoneShape::Sphere { radius: 2.0 };
        let all = [placed("far", 40.0, sphere), placed("near", 10.0, sphere), placed("mid", 22.0, sphere)];
        let (mut out, mut scratch) = (Vec::new(), Vec::new());
        // All of them: nearest first, none faded, the weather's density in each.
        choose(&all, Vec3::ZERO, 8, 2.0, (&mut out, &mut scratch));
        let centers: Vec<f32> = out.iter().map(|volume| volume.center.x).collect();
        assert_eq!(centers, [10.0, 22.0, 40.0]);
        assert!(out.iter().all(|volume| volume.density == 0.2));
        // Two: the second fades by its gap to the third, 18 m, past the fade's 8 m: whole.
        choose(&all, Vec3::ZERO, 2, 1.0, (&mut out, &mut scratch));
        assert_eq!((out.len(), out[1].density), (2, 0.1));
        // Beside the middle one, halfway between the others, they're level: of the two, the lower ID is taken, and
        // the last taken has none of its density.
        choose(&all, Vec3::new(25.0, 0.0, 0.0), 2, 1.0, (&mut out, &mut scratch));
        assert_eq!((out[0].center.x, out[1].center.x, out[1].density), (22.0, 40.0, 0.0), "{out:?}");
        // A camera inside one takes it first.
        choose(&all, Vec3::new(40.0, 0.0, 0.0), 1, 1.0, (&mut out, &mut scratch));
        assert_eq!(out[0].center.x, 40.0);
        // Past the cut, none; nearing it, one fades out from whole, continuously.
        choose(&all, Vec3::new(-(CUT_DISTANCE + 50.0), 0.0, 0.0), 8, 1.0, (&mut out, &mut scratch));
        assert!(out.is_empty(), "{out:?}");
        let near_the_cut = |x: f32| {
            let mut out = Vec::new();
            choose(&all[1..2], Vec3::new(x, 0.0, 0.0), 8, 1.0, (&mut out, &mut Vec::new()));
            out.first().map_or(0.0, |volume| volume.density)
        };
        // `near` is a 2 m sphere at x = 10: its surface lies CUT_DISTANCE from x = 8 − CUT_DISTANCE.
        let edge = 8.0 - CUT_DISTANCE;
        assert_eq!(near_the_cut(edge + CUT_FADE + 1.0), 0.1, "whole inside the fade's start");
        assert!((near_the_cut(edge + CUT_FADE / 2.0) - 0.05).abs() < 1e-4, "half way");
        assert!(near_the_cut(edge + 0.01) < 1e-4, "nothing at the cut");
        assert_eq!(near_the_cut(edge - 0.01), 0.0, "and none past it");
        // No count, or no density, takes none.
        choose(&all, Vec3::ZERO, 0, 1.0, (&mut out, &mut scratch));
        assert!(out.is_empty());
        choose(&all, Vec3::ZERO, 4, 0.0, (&mut out, &mut scratch));
        assert!(out.is_empty());
    }

    #[test]
    fn fog_follows_a_volume_through_a_change_of_rank() {
        let ball = |x| placed("bank", x, ZoneShape::Sphere { radius: 2.0 });
        for cap in [4, 6, 8] {
            let mut all: Vec<_> = (0..cap - 2).map(|_| ball(0.0)).collect();
            all.extend([ball(-10.0), ball(10.0), ball(11.0)]);
            let sample = |x| {
                let mut out = Vec::new();
                choose(&all, Vec3::X * x, cap, 1.0, (&mut out, &mut Vec::new()));
                let bank = out.iter().find(|v| v.center.x == -10.0).unwrap();
                (bank.density, bank.depth(Vec3::ZERO, -Vec3::X, 20.0))
            };
            let (a, depth_a) = sample(-0.001);
            let (b, depth_b) = sample(0.001);
            assert!((a - b).abs() < 0.0001 && (depth_a - depth_b).abs() < 0.001);
            let inside: Vec<_> = (0..=cap).map(|_| ball(0.0)).collect();
            let mut out = Vec::new();
            choose(&inside, Vec3::ZERO, cap, 1.0, (&mut out, &mut Vec::new()));
            assert!(out.iter().all(|v| v.density == 0.1));
        }
    }

    #[test]
    fn a_frame_lifts_by_the_carried_light_first_then_the_nearest_that_reach_a_dark_volume() {
        let cave = FogVolume {
            center: Vec3::new(50.0, 0.0, 0.0),
            shape: FogVolumeShape::Box { half_extents: Vec3::new(10.0, 4.0, 10.0) },
            density: 0.1,
            darkness: 0.9,
            ..FogVolume::default()
        };
        let lift = |x: f32| FogLift { position: Vec3::new(x, 0.0, 0.0), radius: 4.0 };
        // Torches at 45, 55, 58 and 120 (out of reach), and the carried light at 62, the farthest of those near.
        let lights = [
            (lift(55.0), false),
            (lift(120.0), false),
            (lift(45.0), false),
            (lift(62.0), true),
            (lift(58.0), false),
        ];
        let (mut out, mut scratch) = (Vec::new(), Vec::new());
        lifts(lights, (&[cave], Vec3::new(40.0, 0.0, 0.0), 2), (&mut out, &mut scratch));
        assert_eq!(out, [lift(62.0), lift(45.0)], "the carried light, then the nearest the camera");
        lifts(lights, (&[cave], Vec3::new(40.0, 0.0, 0.0), 4), (&mut out, &mut scratch));
        assert_eq!(out, [lift(62.0), lift(45.0), lift(55.0), lift(58.0)], "none out of reach");
        // A box reaches to its corners: a short circle near one, 15.6 m from the centre of a 20 m cube, lifts it.
        let cube = FogVolume { shape: FogVolumeShape::Box { half_extents: Vec3::splat(10.0) }, ..cave };
        let corner = FogLift { position: cave.center + Vec3::new(9.0, -9.0, 9.0), radius: 3.6 };
        lifts([(corner, false)], (&[cube], Vec3::ZERO, 4), (&mut out, &mut scratch));
        assert_eq!(out, [corner]);
        // An ellipsoid's reach is its largest radius: the same circle past it lifts nothing.
        let round = FogVolume { shape: FogVolumeShape::Ellipsoid { radii: Vec3::splat(10.0) }, ..cave };
        lifts([(corner, false)], (&[round], Vec3::ZERO, 4), (&mut out, &mut scratch));
        assert!(out.is_empty());
        // No dark volume drawn, nothing to lift; nor a light with no lit circle.
        let plain = FogVolume { darkness: 0.0, ..cave };
        lifts(lights, (&[plain], Vec3::ZERO, 4), (&mut out, &mut scratch));
        assert!(out.is_empty());
        lifts(
            [(FogLift { radius: 0.0, ..lift(50.0) }, true)],
            (&[cave], Vec3::ZERO, 4),
            (&mut out, &mut scratch),
        );
        assert!(out.is_empty());
        // How dark the air is where one stands: the darkest drawn volume holding it, with darkness and density.
        let inside = Vec3::new(52.0, 1.0, 3.0);
        assert_eq!(darkness_at(&[cave], inside), 0.9);
        assert_eq!(darkness_at(&[cave], Vec3::new(70.0, 1.0, 3.0)), 0.0);
        let dim = FogVolume { darkness: 0.5, ..cave };
        assert_eq!(darkness_at(&[dim, cave], inside), 0.9);
        assert_eq!(darkness_at(&[FogVolume { density: 0.0, ..cave }], inside), 0.0, "thinned to nothing");
        assert_eq!(darkness_at(&[plain], inside), 0.0);
        assert_eq!(darkness_at(&[], inside), 0.0, "none drawn");
    }

    #[test]
    fn a_flicker_repeats_at_a_fixed_clock_and_stays_in_its_band() {
        let at = |seconds: f64| flicker(0.4, 8.0, 0x5eed, seconds);
        let samples: Vec<f32> = (0..2000).map(|frame| at(f64::from(frame) / 60.0)).collect();
        assert!(samples.iter().all(|&share| (0.6..=1.0).contains(&share)), "within 1 − amplitude and 1");
        let (low, high) = samples.iter().fold((1.0f32, 0.0f32), |(low, high), &v| (low.min(v), high.max(v)));
        assert!(high - low > 0.2, "it moves: {low} to {high}");
        // The same clock, the same bits, whatever came before; another seed gutters apart.
        assert_eq!(at(12.345).to_bits(), at(12.345).to_bits());
        assert_eq!(at(12.345).to_bits(), flicker(0.4, 8.0, 0x5eed, 12.345).to_bits());
        assert_ne!(at(12.345), flicker(0.4, 8.0, 0xbeef, 12.345));
        // Continuous across a step: no pop as the noise moves on.
        let step = 3.0 / 8.0;
        assert!((at(step - 1e-6) - at(step + 1e-6)).abs() < 1e-3);
        // No amplitude is steady; a clock that isn't finite is steady too.
        assert_eq!(flicker(0.0, 8.0, 1, 3.3), 1.0);
        assert_eq!(flicker(0.4, 8.0, 1, f64::NAN), 1.0);
        // Pinned, so a change to the noise is seen: a phone and a desktop draw the same torch.
        assert_eq!(flicker(0.4, 8.0, 0x5eed, 1.5).to_bits(), FLICKER_PIN);
    }
}
