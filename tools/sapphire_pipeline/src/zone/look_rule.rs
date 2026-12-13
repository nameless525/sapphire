//! One look rule for every zone's day (M6 W23), and what a cook warns of a document that breaks it.
//!
//! The look-dev town, the arena and the district hold one look: coloured shadows under a warm key, and air that
//! carries depth by going toward the sky's colour. Three lines hold the part of it that numbers can:
//!
//! - **The far fog by day:** at each key from 06:00 to 18:00 ([`DAY`]), every channel of the far layer's colour is
//!   within [`FAR_TINT_REACH`] of 1. The colour is a tint on the sky's horizon (`sapphire_look::Fog::far`), so near
//!   white is near the key's own horizon colour.
//! - **The shadow tint:** at every key, at any hour, a saturation of [`SHADOW_SATURATION`] or more.
//! - **The distance desaturation:** [`OPEN_DESATURATION`] or less, for a material whose stylization ends over open
//!   land ([`OPEN_LAND`]).
//!
//! A break is a warning and never a refusal: the document cooks to the bytes it would anyway, and the cook says so
//! on every run ([`CookedAsset::warning`](crate::cook::CookedAsset::warning)). A zone's day warns on the zone, an
//! environment, foliage or terrain material on itself.
//!
//! # What it doesn't judge
//!
//! Passing isn't the look: a zone is still judged by eye. The nature day from before M6 W20, which W20 replaced for
//! its look, breaks no line here. The rule doesn't judge:
//!
//! - **the horizon's own colour:** the far fog is held near it, so a pale or white horizon gives a white distance
//!   that passes, as does an even grey tint within the reach;
//! - **stars, a nebula or a moon by day;**
//! - **a material on open land that ends by 250 m:** nothing in a material says where it stands, so the nature
//!   trees' old 0.45 by 140 m passes as a street's does;
//! - **an hour with no key:** a day keyed only outside 06:00 to 18:00 has no far fog judged, though its keys show
//!   by day too.
//!
//! Only a day is held to it. An atmosphere volume's look isn't (a cave's far fog is dark on purpose), nor a weather
//! state's (a storm is grey), nor a cutscene's keys. A zone that names no day takes the stage's, which no cook
//! reads: `sapphire_world`'s default day is held to the rule by a test here.

use std::fmt::{self, Display, Formatter};
use std::ops::RangeInclusive;
use std::path::Path;

use sapphire_assets::material::{AnyMaterialDocument, DistanceStylization};
use sapphire_tod::TodTimeline;
use sapphire_zone::ZoneDocument;

use super::{day_text, read_document};
use crate::sources::Sources;

/// The hours whose far fog the rule holds. Outside them the sky is dark, and the fog may leave it.
pub const DAY: RangeInclusive<f32> = 6.0..=18.0;

/// How far from 1 a channel of the far fog's tint may stand by day: enough for a pale sky blue (0.8 in red), where
/// more lays a colour over the distance that the sky behind it doesn't have.
pub const FAR_TINT_REACH: f32 = 0.2;

/// The least saturation (one less its least channel over its greatest) of a shadow tint: under it shade reads grey.
pub const SHADOW_SATURATION: f32 = 0.3;

/// The most colour a material may lose over open land: past it distance goes grey, where the fog should turn it
/// toward the sky.
pub const OPEN_DESATURATION: f32 = 0.15;

/// Where a stylization ends that draws open land, in metres: past the first and no farther than the second.
/// Streets and rooms end nearer (the look-dev town's at 220 m), and the far ring of mountains farther; both lose
/// more colour than this by design.
pub const OPEN_LAND: (f32, f32) = (250.0, 1000.0);

/// What a value may miss its line by: an authored decimal's rounding, so a value written on the line keeps it.
const ROUNDING: f32 = 1.0e-4;

/// One line of the rule that a document breaks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Break {
    /// `fog.far.color` at a day key.
    FarFog { hours: f32, color: [f32; 3] },
    /// `shadow_tint` at a key.
    ShadowTint { hours: f32, tint: [f32; 3], saturation: f32 },
    /// A material's `distance.desaturation`.
    Desaturation { desaturation: f32, end: f32 },
}

impl Display for Break {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::FarFog { hours, color: [r, g, b] } => write!(
                f,
                "at {} `fog.far.color` is ({r}, {g}, {b}), a channel more than {FAR_TINT_REACH} from 1 by day (it \
                 tints the sky's horizon)",
                Clock(*hours)
            ),
            Self::ShadowTint { hours, tint: [r, g, b], saturation } => write!(
                f,
                "at {} `shadow_tint` is ({r}, {g}, {b}), of saturation {saturation:.4}, under {SHADOW_SATURATION}",
                Clock(*hours)
            ),
            Self::Desaturation { desaturation, end } => write!(
                f,
                "`distance.desaturation` is {desaturation} by {end} m, over {OPEN_DESATURATION} for open land (an \
                 `end` past {} m, to {} m), where the fog carries depth",
                OPEN_LAND.0, OPEN_LAND.1
            ),
        }
    }
}

/// Hours since midnight as a clock shows them.
struct Clock(f32);

impl Display for Clock {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let minutes = (self.0 * 60.0).round() as u32;
        write!(f, "{:02}:{:02}", minutes / 60, minutes % 60)
    }
}

/// What breaks the rule in `day`, in its keys' order. A key is judged on the groups it holds, and a far layer of no
/// density, which draws nothing, isn't judged.
#[must_use]
pub fn day(day: &TodTimeline) -> Vec<Break> {
    let mut breaks = Vec::new();
    for key in day.keys() {
        let hours = key.time;
        if let Some(far) = key.fog.as_ref().map(|fog| fog.far)
            && DAY.contains(&hours)
            && far.density > 0.0
            && far.color.iter().any(|channel| (channel - 1.0).abs() > FAR_TINT_REACH + ROUNDING)
        {
            breaks.push(Break::FarFog { hours, color: far.color });
        }
        if let Some(tint) = key.shadow_tint {
            let saturation = saturation(tint);
            if saturation < SHADOW_SATURATION - ROUNDING {
                breaks.push(Break::ShadowTint { hours, tint, saturation });
            }
        }
    }
    breaks
}

/// What breaks the rule in a material's `distance`, if anything does.
#[must_use]
pub fn distance(distance: &DistanceStylization) -> Option<Break> {
    let DistanceStylization { end, desaturation, .. } = *distance;
    let (past, to) = OPEN_LAND;
    (end > past && end <= to && desaturation > OPEN_DESATURATION + ROUNDING)
        .then_some(Break::Desaturation { desaturation, end })
}

/// A colour's saturation: black, which has no hue, has none.
fn saturation(color: [f32; 3]) -> f32 {
    let greatest = color.into_iter().fold(0.0, f32::max);
    let least = color.into_iter().fold(greatest, f32::min);
    if greatest > 0.0 { 1.0 - least / greatest } else { 0.0 }
}

/// The cook's warning for the zone `document` at `zone`: what its day breaks, by the day's file. None for a day
/// that doesn't read, which is the cook's to refuse.
pub(crate) fn zone_warning(zone: &Path, document: &ZoneDocument, files: &Sources) -> Option<String> {
    let named = document.day.as_deref()?;
    let (_, bytes) = read_document(zone, "day", named, files).ok()?;
    let timeline = TodTimeline::from_ron(&day_text(bytes).ok()?).ok()?;
    warning(&format!("its day {named:?}"), &day(&timeline))
}

/// The cook's warning for a material, if it's of a family with a distance stylization and breaks the rule.
pub(crate) fn material_warning(document: &AnyMaterialDocument) -> Option<String> {
    let stylization = match document {
        AnyMaterialDocument::Environment(material) => &material.distance,
        AnyMaterialDocument::Foliage(material) => &material.distance,
        AnyMaterialDocument::Terrain(material) => &material.distance,
        AnyMaterialDocument::AnimeCharacter(_)
        | AnyMaterialDocument::Sky(_)
        | AnyMaterialDocument::FogCard(_)
        | AnyMaterialDocument::Water(_) => return None,
    };
    warning("it", distance(stylization).as_slice())
}

/// One warning listing `breaks` in order, if there are any.
fn warning(what: &str, breaks: &[Break]) -> Option<String> {
    let listed: Vec<String> = breaks.iter().map(Break::to_string).collect();
    (!listed.is_empty()).then(|| format!("{what} breaks the look rule: {}", listed.join("; ")))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use sapphire_assets::material::{EnvironmentMaterial, FoliageMaterial, TerrainMaterial, WaterMaterial};
    use sapphire_tod::{FogKey, FogLayerKey, TodKey};

    use super::*;

    /// A file of the repository's.
    fn shipped(relative: &str) -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(relative);
        fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
    }

    fn far(time: f32, color: [f32; 3]) -> TodKey {
        let far = FogLayerKey { color, density: 0.001, start: 0.0 };
        TodKey { time, fog: Some(FogKey { far, ..FogKey::default() }), ..TodKey::default() }
    }

    fn tint(time: f32, tint: [f32; 3]) -> TodKey {
        TodKey { time, shadow_tint: Some(tint), ..TodKey::default() }
    }

    fn of(key: TodKey) -> Vec<Break> {
        day(&TodTimeline::new(vec![key]).expect("a timeline"))
    }

    /// The far fog's line, on both its sides, at both its ends, and only by day and where the layer draws.
    #[test]
    fn a_days_far_fog_stays_near_its_horizon() {
        for (hours, color) in [
            (13.0, [1.0, 1.0, 1.0]),
            (13.0, [0.8, 0.93, 1.0]),
            (13.0, [1.2, 1.0, 1.0]),
            (5.99, [0.5, 0.6, 1.0]),
            (18.01, [0.5, 0.6, 1.0]),
        ] {
            assert_eq!(of(far(hours, color)), [], "{hours}: {color:?}");
        }
        for (hours, color) in [(6.0, [0.79, 0.93, 1.0]), (13.0, [1.0, 1.21, 1.0]), (18.0, [1.0, 1.0, 0.79])] {
            assert_eq!(of(far(hours, color)), [Break::FarFog { hours, color }]);
        }
        let mut clear = far(13.0, [0.0; 3]);
        clear.fog.as_mut().expect("fog").far.density = 0.0;
        assert_eq!(of(clear), [], "a layer of no density draws nothing");
    }

    /// The shadow tint's line, on both its sides, at any hour: it's a ratio, so a dark tint is held as a bright
    /// one is, and a grey or black one has no colour at all.
    #[test]
    fn a_shadow_tint_is_coloured_at_every_hour() {
        for color in [[0.7, 0.8, 1.0], [0.35, 0.4, 0.5], [0.07, 0.08, 0.1]] {
            for hours in [0.0, 13.0, 23.0] {
                assert_eq!(of(tint(hours, color)), [], "{hours}: {color:?}");
            }
        }
        for (color, expected) in [([0.71, 0.8, 1.0], 0.29), ([0.2; 3], 0.0), ([0.0; 3], 0.0)] {
            for hours in [0.0, 13.0, 23.0] {
                let breaks = of(tint(hours, color));
                let [Break::ShadowTint { hours: at, tint, saturation }] = breaks[..] else {
                    panic!("{hours}: {color:?}: {breaks:?}");
                };
                assert_eq!((at, tint), (hours, color));
                assert!((saturation - expected).abs() < 1.0e-4, "{color:?}: {saturation}");
            }
        }
    }

    /// The desaturation's line on both its sides, and the range it holds on both ends of it.
    #[test]
    fn open_land_keeps_its_colour_with_distance() {
        let at = |end, desaturation| distance(&DistanceStylization { start: 30.0, end, desaturation });
        for end in [250.5, 400.0, 1000.0] {
            assert_eq!(at(end, 0.15), None, "{end} m");
            assert_eq!(at(end, 0.16), Some(Break::Desaturation { desaturation: 0.16, end }));
        }
        for end in [140.0, 220.0, 250.0, 1000.5, 3200.0] {
            assert_eq!(at(end, 0.5), None, "{end} m: a street's or the far ring's");
        }
    }

    /// The words a cook prints: every break of one document in one warning, by key and field, in order.
    #[test]
    fn a_warning_names_the_key_the_field_the_value_and_the_line() {
        let keys = vec![
            TodKey { shadow_tint: Some([0.2; 3]), ..far(7.25, [0.5, 0.9, 1.0]) },
            TodKey { shadow_tint: Some([0.1, 0.1, 0.4]), ..far(13.0, [0.8, 0.9, 1.0]) },
            TodKey { shadow_tint: Some([0.8, 0.8, 1.0]), ..far(23.0, [0.1, 0.1, 0.1]) },
        ];
        let breaks = day(&TodTimeline::new(keys).expect("a timeline"));
        assert_eq!(
            warning("its day \"day.ron\"", &breaks).as_deref(),
            Some(
                "its day \"day.ron\" breaks the look rule: at 07:15 `fog.far.color` is (0.5, 0.9, 1), a channel more \
                 than 0.2 from 1 by day (it tints the sky's horizon); at 07:15 `shadow_tint` is (0.2, 0.2, 0.2), of \
                 saturation 0.0000, under 0.3; at 23:00 `shadow_tint` is (0.8, 0.8, 1), of saturation 0.2000, under 0.3"
            )
        );
        assert_eq!(warning("it", &[]), None);
    }

    /// Each family with a distance stylization is held to the line; a family without one has nothing to hold.
    #[test]
    fn a_material_of_each_family_with_a_distance_warns() {
        let drab = DistanceStylization { start: 30.0, end: 400.0, desaturation: 0.4 };
        let expected = "it breaks the look rule: `distance.desaturation` is 0.4 by 400 m, over 0.15 for open land \
                        (an `end` past 250 m, to 1000 m), where the fog carries depth";
        for material in [
            AnyMaterialDocument::Environment(EnvironmentMaterial { distance: drab, ..Default::default() }),
            AnyMaterialDocument::Foliage(FoliageMaterial { distance: drab, ..Default::default() }),
            AnyMaterialDocument::Terrain(TerrainMaterial { distance: drab, ..Default::default() }),
        ] {
            assert_eq!(material_warning(&material).as_deref(), Some(expected), "{material:?}");
        }
        for material in [
            AnyMaterialDocument::Environment(EnvironmentMaterial::default()),
            AnyMaterialDocument::Foliage(FoliageMaterial::default()),
            AnyMaterialDocument::Water(WaterMaterial::default()),
        ] {
            assert_eq!(material_warning(&material), None, "{material:?}");
        }
    }

    /// Every shipped day keeps the rule: each a zone names, and the default day, which a zone naming none takes
    /// and no cook reads.
    #[test]
    fn every_shipped_day_keeps_the_rule() {
        for file in [
            "crates/sapphire_world/default_day.ron",
            "content/lookdev/lookdev_day.ron",
            "content/zones/proving_hub/proving_hub_day.ron",
            "bench/district/district_day.ron",
            "bench/nature/nature_day.ron",
        ] {
            let timeline = TodTimeline::from_ron(&shipped(file)).expect(file);
            assert_eq!(day(&timeline), [], "{file}");
        }
    }

    /// The town's materials, which lose 0.4 by 220 m, and the far mountains, 0.35 by 3,200 m, are out of the open
    /// land's range by design, and no other material shipped breaks the rule.
    #[test]
    fn no_shipped_material_warns() {
        fn visit(dir: &Path, judged: &mut usize) {
            for entry in fs::read_dir(dir).expect("a folder") {
                let path = entry.expect("an entry").path();
                if path.is_dir() {
                    visit(&path, judged);
                } else if crate::material::is_source(&path) {
                    let document = crate::material::read(&fs::read(&path).expect("readable"))
                        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
                    assert_eq!(material_warning(&document), None, "{}", path.display());
                    *judged += 1;
                }
            }
        }
        let mut judged = 0;
        visit(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content"), &mut judged);
        assert!(judged >= 25, "the town's 24 and the mountains among {judged}");
    }
}
