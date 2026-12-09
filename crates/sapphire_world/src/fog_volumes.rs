//! A zone's fog volumes as a frame draws them (M6 V2): the world places each by the zone's one shape
//! ([`VolumeShape`], m6-plan §3, "One volume shape") and chooses a frame's nearest the camera, the renderer's tier's
//! count of them, for the frame packet's `fog_volumes` (`sapphire_look::fog::FogVolume`, whose module has the
//! model the renderer draws).
//!
//! **Which a frame takes:** the nearest by the distance from the camera to each shape, 0 inside it, so the camera's
//! own volume comes first; equal distances go to the earlier, the zone's ascending ID. Past the tier's count the
//! last chosen fades out as the first left out comes level with it, over [`FADE_DISTANCE`] of the gap between them,
//! so neither pops as the camera walks: the two swap where both are at zero. None farther than [`CUT_DISTANCE`]
//! is taken, and one fades out over the last [`CUT_FADE`] before it, so a frame anywhere else in a large zone
//! pays for none, and a volume that comes into range does so from nothing. The weather's fog density
//! (`WeatherEnvironment::fog_density`) scales every density.

use sapphire_look::{FogVolume, FogVolumeShape};
use sapphire_math::Vec3;
use sapphire_zone::CookedFogVolume;

use crate::tod::VolumeShape;

/// Metres of gap between the last volume a frame takes and the first it leaves out over which the last fades in.
pub const FADE_DISTANCE: f32 = 8.0;

/// The farthest from the camera to its shape a volume is taken, in metres: past the distance at which a local
/// mist reads apart from the height fog it stands in, and past the far end of a valley seen from its rim.
pub const CUT_DISTANCE: f32 = 400.0;

/// Metres before [`CUT_DISTANCE`] over which a volume fades out, as the camera walks away from it.
pub const CUT_FADE: f32 = 48.0;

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

/// Writes into `out` (cleared first) the `count` of `placed` nearest `eye` within [`CUT_DISTANCE`], the nearest
/// first, each density times `density` (the weather's), the last and the far faded as the [module docs](self)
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
    for (at, &(distance, index)) in scratch[..taken].iter().enumerate() {
        // Sorted nearest first, so none after this one is in range either.
        if distance >= CUT_DISTANCE {
            break;
        }
        let mut fade = ((CUT_DISTANCE - distance) / CUT_FADE).min(1.0);
        if at + 1 == taken
            && let Some(&(next, _)) = scratch.get(taken)
        {
            fade = fade.min(((next - distance) / FADE_DISTANCE).clamp(0.0, 1.0));
        }
        let volume = placed[index].volume;
        out.push(FogVolume { density: volume.density * density * fade, ..volume });
    }
}

#[cfg(test)]
mod tests {
    use sapphire_zone::ZoneShape;

    use super::*;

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
}
