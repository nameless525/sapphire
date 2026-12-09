//! A zone's fog volumes (M6 V2): local fog a level designer places, a valley's mist, a cave's haze, a marsh's low
//! fog, as presentation alone.
//!
//! Each is a density inside one of the zone's shapes ([`ZoneShape`], m6-plan §3, "One volume shape"), which the
//! renderer adds to the frame's fog along every view ray through it (`sapphire_look::fog::FogVolume` has the
//! model): its colour, or the height layer's where it gives none; how fast it thins with height above its centre;
//! and how many metres its edge softens over, inward from its surface, at most its shape's least extent (its least
//! radius or half-extent), so its heart always takes its whole density.
//!
//! ```ron
//! fog_volumes: [
//!     (id: "5e01b7c2", name: "valley_mist", position: (0.0, 2.0, 40.0), shape: Ellipsoid(radii: (40.0, 6.0, 24.0), yaw: 20.0), density: 0.08, falloff: 0.3, edge: 6.0),
//!     (id: "9a44d0e3", name: "cave_haze", position: (-30.0, 1.5, 0.0), shape: Box(half_extents: (8.0, 3.0, 12.0)), density: 0.05, color: (0.32, 0.34, 0.4)),
//! ],
//! ```
//!
//! A zone holds at most [`MAX_FOG_VOLUMES`] (spec §3.4); a frame draws its tier's nearest (8, 8, 6 and 4), which
//! the stage chooses each frame. A density is extinction per metre at the centre's height, from 0 to
//! [`MAX_FOG_DENSITY`]; the weather's fog density scales it as the frame draws it.
//!
//! A volume may be dark (M6 V3): its `darkness`, 0 to 1, takes the light out of what its fog shows, so a cave's
//! air thickens to black with distance, and lights lift it near them (`sapphire_look::fog`'s "Darkness"): the
//! zone's lights, a torch's flicker with them, and the party's carried light, which comes on inside a volume this
//! dark or darker ([`CARRIED_DARKNESS`]).
//!
//! **Presentation only:** volumes cook into [`ZonePresentation::fog_volumes`](crate::ZonePresentation), by
//! ascending ID, which no digest reads, so placing them moves no replay.

use bevy_reflect::Reflect;
use sapphire_core::Name;
use serde::{Deserialize, Serialize};

use crate::cooked::{ArchivedZonePresentation, check_ids};
use crate::document::{ZoneError, check_distinct, check_names, check_position};
use crate::shape::ZoneShape;

/// The most fog volumes a zone may hold (spec §3.4).
pub const MAX_FOG_VOLUMES: usize = 64;
/// The densest a fog volume may be, extinction per metre: a metre of it keeps e⁻¹ of the light behind.
pub const MAX_FOG_DENSITY: f32 = 1.0;
/// The fastest a fog volume may thin with height, per metre.
pub const MAX_FOG_FALLOFF: f32 = 10.0;
/// The brightest a fog volume's colour may be, each linear channel.
pub const MAX_FOG_COLOR: f32 = 16.0;
/// The least darkness of a fog volume the party's lead carries a light inside (M6 V3).
pub const CARRIED_DARKNESS: f32 = 0.5;

/// One fog volume of a zone (see the [module docs](self)).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct ZoneFogVolume {
    /// Unique among the zone's IDs: what an editor selects it by (the [`ids`](crate::ids) module), whatever its
    /// name says.
    #[serde(default)]
    pub id: String,
    /// Unique among the zone's fog volumes: what the cooked volume is (its [`Name`] hash).
    pub name: String,
    /// Its centre, in metres.
    pub position: [f32; 3],
    pub shape: ZoneShape,
    /// Extinction per metre at its centre's height, 0 to [`MAX_FOG_DENSITY`].
    pub density: f32,
    /// Linear RGB, each channel 0 to [`MAX_FOG_COLOR`]; left out, the height layer's colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[f32; 3]>,
    /// How fast it thins with height above its centre (and thickens below it), per metre, 0 to
    /// [`MAX_FOG_FALLOFF`]; 0, the default, keeps its density throughout.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub falloff: f32,
    /// Metres its edge softens over, inward from its surface, at most its shape's least extent; 0, the default, is
    /// a hard edge.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub edge: f32,
    /// How much of the light its fog scatters is taken out (M6 V3), 0 to 1: 0, the default, is ordinary fog; 1 is
    /// black fog that lights lift near them. At [`CARRIED_DARKNESS`] or more the party's lead carries a light
    /// inside it.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub darkness: f32,
}

#[allow(clippy::trivially_copy_pass_by_ref, reason = "serde's `skip_serializing_if` passes a reference")]
fn is_zero(value: &f32) -> bool {
    *value == 0.0
}

/// A fog volume, cooked: see [`ZoneFogVolume`].
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedFogVolume {
    /// The name's hash ([`Name`]).
    pub id: u64,
    pub name: String,
    /// Its centre, in the zone's space.
    pub position: [f32; 3],
    pub shape: ZoneShape,
    pub density: f32,
    pub color: Option<[f32; 3]>,
    pub falloff: f32,
    pub edge: f32,
    pub darkness: f32,
}

impl ArchivedCookedFogVolume {
    /// The cooked volume as plain values.
    #[must_use]
    pub fn to_native(&self) -> CookedFogVolume {
        let three = |values: &[rkyv::rend::f32_le; 3]| values.each_ref().map(|value| value.to_native());
        CookedFogVolume {
            id: self.id.to_native(),
            name: self.name.as_str().to_owned(),
            position: three(&self.position),
            shape: self.shape.to_native(),
            density: self.density.to_native(),
            color: self.color.as_ref().map(three),
            falloff: self.falloff.to_native(),
            edge: self.edge.to_native(),
            darkness: self.darkness.to_native(),
        }
    }
}

/// The least of a shape's radii or half-extents, in metres: the widest edge a volume of it may soften over.
fn least_extent(shape: ZoneShape) -> f32 {
    match shape {
        ZoneShape::Sphere { radius } => radius,
        ZoneShape::Box { half_extents: extents, .. } | ZoneShape::Ellipsoid { radii: extents, .. } => {
            extents.into_iter().fold(f32::INFINITY, f32::min)
        }
    }
}

/// What a fog volume's values must be, by their field names: `density`, `color`, `falloff`, `edge` and
/// `darkness`, the edge no wider than `shape`'s least extent (a checked shape's).
fn check_values(
    shape: ZoneShape,
    density: f32,
    color: Option<[f32; 3]>,
    (falloff, edge, darkness): (f32, f32, f32),
) -> Result<(), (&'static str, String)> {
    let within = |value: f32, most: f32| value.is_finite() && (0.0..=most).contains(&value);
    if !within(density, MAX_FOG_DENSITY) {
        return Err(("density", format!("{density} isn't from 0 to {MAX_FOG_DENSITY} per metre")));
    }
    if let Some(color) = color.filter(|color| !color.iter().all(|&channel| within(channel, MAX_FOG_COLOR))) {
        return Err(("color", format!("{color:?} isn't each from 0 to {MAX_FOG_COLOR}")));
    }
    if !within(falloff, MAX_FOG_FALLOFF) {
        return Err(("falloff", format!("{falloff} isn't from 0 to {MAX_FOG_FALLOFF} per metre")));
    }
    let least = least_extent(shape);
    if !within(edge, least) {
        return Err(("edge", format!("{edge} isn't from 0 to its shape's least extent, {least} m")));
    }
    if !within(darkness, 1.0) {
        return Err(("darkness", format!("{darkness} isn't from 0 to 1")));
    }
    Ok(())
}

/// Whether a document's fog volumes are some a cook can take, naming the field of what isn't.
pub(crate) fn check(volumes: &[ZoneFogVolume]) -> Result<(), ZoneError> {
    check_count(volumes.len())?;
    check_names("fog_volumes", volumes.iter().map(|volume| volume.name.as_str()))?;
    for (index, volume) in volumes.iter().enumerate() {
        let invalid = |name: &str| {
            let field = format!("fog_volumes[{index}].{name}");
            move |problem: String| ZoneError::invalid(field, problem)
        };
        check_position(volume.position).map_err(invalid("position"))?;
        volume.shape.check().map_err(invalid("shape"))?;
        let shading = (volume.falloff, volume.edge, volume.darkness);
        check_values(volume.shape, volume.density, volume.color, shading).map_err(|(field, problem)| {
            ZoneError::invalid(format!("fog_volumes[{index}].{field}"), problem)
        })?;
    }
    Ok(())
}

fn check_count(count: usize) -> Result<(), ZoneError> {
    if count > MAX_FOG_VOLUMES {
        let problem = format!("{count} fog volumes is more than the {MAX_FOG_VOLUMES} a zone may hold");
        return Err(ZoneError::invalid("fog_volumes", problem));
    }
    Ok(())
}

/// A checked document's fog volumes, cooked by ascending ID.
pub(crate) fn cook(volumes: &[ZoneFogVolume]) -> Result<Vec<CookedFogVolume>, ZoneError> {
    check(volumes)?;
    let mut cooked: Vec<CookedFogVolume> = volumes
        .iter()
        .map(|volume| CookedFogVolume {
            id: Name::new(&volume.name).as_u64(),
            name: volume.name.clone(),
            position: volume.position,
            shape: volume.shape,
            density: volume.density,
            color: volume.color,
            falloff: volume.falloff,
            edge: volume.edge,
            darkness: volume.darkness,
        })
        .collect();
    cooked.sort_unstable_by_key(|volume| volume.id);
    check_distinct("fog_volumes", &cooked, |volume| (volume.id, &volume.name))?;
    Ok(cooked)
}

/// Whether a cooked zone's fog volumes are ones a cook would write, whatever wrote them: at most
/// [`MAX_FOG_VOLUMES`], by ascending ID, each good.
pub(crate) fn validate(presentation: &ArchivedZonePresentation) -> Result<(), ZoneError> {
    let volumes = &presentation.fog_volumes;
    check_count(volumes.len())?;
    check_ids("fog_volumes", volumes.iter().map(|volume| (volume.id.to_native(), volume.name.as_str())))?;
    for volume in volumes.iter() {
        let volume = volume.to_native();
        let invalid = |problem: String| ZoneError::invalid(format!("fog volume `{}`", volume.name), problem);
        check_position(volume.position).map_err(invalid)?;
        volume.shape.check().map_err(invalid)?;
        check_values(
            volume.shape,
            volume.density,
            volume.color,
            (volume.falloff, volume.edge, volume.darkness),
        )
        .map_err(|(field, problem)| invalid(format!("its `{field}`: {problem}")))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ZoneDocument;

    fn document(volumes: &str) -> Result<ZoneDocument, ZoneError> {
        ZoneDocument::from_ron(&format!(
            r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 32.0), fog_volumes: [{volumes}]))"#
        ))
    }

    fn mist(more: &str) -> String {
        format!(
            r#"(id: "mist", name: "mist", position: (4.0, 1.0, -6.0), shape: Ellipsoid(radii: (20.0, 4.0, 12.0), yaw: 15.0), density: 0.08{more})"#
        )
    }

    #[test]
    fn a_volume_takes_its_defaults_and_writes_only_what_it_sets() {
        let read = document(&mist("")).expect("a good document");
        let volume = &read.fog_volumes[0];
        assert_eq!((volume.color, volume.falloff, volume.edge, volume.darkness), (None, 0.0, 0.0, 0.0));
        let text = sapphire_serialize::to_ron(&read).expect("writes");
        assert!(!["falloff", "edge", "color", "darkness"].iter().any(|field| text.contains(field)), "{text}");
        assert_eq!(ZoneDocument::from_ron(&text).expect("reads back"), read);
        let full = document(&mist(", color: (0.3, 0.4, 0.5), falloff: 0.25, edge: 3.0, darkness: 0.9"))
            .expect("every field");
        assert_eq!(full.fog_volumes[0].color, Some([0.3, 0.4, 0.5]));
        assert_eq!(full.fog_volumes[0].darkness, 0.9);
        assert_eq!(cook(&full.fog_volumes).expect("cooks")[0].darkness, 0.9, "cooks as placed");
        let none = document("").expect("no fog volumes");
        assert!(!sapphire_serialize::to_ron(&none).expect("writes").contains("fog_volumes"));
    }

    /// Every refusal names its field, in the document's check (which the cook and `check` run too).
    #[test]
    fn a_bad_volume_is_refused_by_its_field() {
        let cases = [
            (
                mist("").replace("radii: (20.0, 4.0, 12.0)", "radii: (20.0, 0.0, 12.0)"),
                "fog_volumes[0].shape",
                "",
            ),
            (mist("").replace("yaw: 15.0", "yaw: NaN"), "fog_volumes[0].shape", "yaw"),
            (mist("").replace("(4.0, 1.0, -6.0)", "(4.0, inf, -6.0)"), "fog_volumes[0].position", ""),
            (mist("").replace("density: 0.08", "density: 1.5"), "fog_volumes[0].density", "from 0 to 1"),
            (mist("").replace("density: 0.08", "density: -0.1"), "fog_volumes[0].density", ""),
            (mist("").replace("density: 0.08", "density: NaN"), "fog_volumes[0].density", ""),
            (mist(", color: (0.3, -1.0, 0.5)"), "fog_volumes[0].color", "from 0 to 16"),
            (mist(", color: (0.3, 17.0, 0.5)"), "fog_volumes[0].color", ""),
            (mist(", falloff: 11.0"), "fog_volumes[0].falloff", "from 0 to 10"),
            (mist(", edge: -2.0"), "fog_volumes[0].edge", ""),
            (mist(", edge: 4.5"), "fog_volumes[0].edge", "least extent, 4 m"),
            (mist(", edge: inf"), "fog_volumes[0].edge", ""),
            (mist(", darkness: 1.5"), "fog_volumes[0].darkness", "from 0 to 1"),
            (mist(", darkness: -0.5"), "fog_volumes[0].darkness", ""),
            (mist(", darkness: NaN"), "fog_volumes[0].darkness", ""),
            (
                format!("{}, {}", mist(""), mist("").replace(r#"id: "mist""#, r#"id: "other""#)),
                "fog_volumes[1].name",
                "earlier",
            ),
        ];
        for (volumes, field, says) in cases {
            let message = document(&volumes).expect_err(field).to_string();
            assert!(
                message.contains(field) && message.contains(says),
                "`{message}` must name `{field}` ({says})"
            );
        }
        let message = document(&mist(", thickness: 1.0")).expect_err("unknown").to_string();
        assert!(message.contains("thickness"), "{message}");
        let crowded: Vec<String> =
            (0..=MAX_FOG_VOLUMES).map(|index| mist("").replace("mist", &format!("mist_{index}"))).collect();
        assert!(document(&crowded[..MAX_FOG_VOLUMES].join(", ")).is_ok(), "64 fit");
        let message = document(&crowded.join(", ")).expect_err("65").to_string();
        assert!(message.contains("`fog_volumes`") && message.contains("more than the 64"), "{message}");
    }

    /// The cook writes each volume as placed, by ascending ID, and refuses what the check refuses.
    #[test]
    fn volumes_cook_by_ascending_id_as_placed() {
        let haze = r#"(id: "haze", name: "haze", position: (-3.0, 0.5, 2.0), shape: Box(half_extents: (4.0, 2.0, 6.0)), density: 0.05, color: (0.3, 0.3, 0.35))"#;
        let pond = r#"(id: "pond", name: "pond", position: (8.0, 0.0, 9.0), shape: Sphere(radius: 5.0), density: 0.2, edge: 2.0)"#;
        let read = document(&format!("{}, {haze}, {pond}", mist(", falloff: 0.3"))).expect("a good document");
        let cooked = cook(&read.fog_volumes).expect("cooks");
        assert!(cooked.windows(2).all(|pair| pair[0].id < pair[1].id), "by ascending ID");
        let haze = cooked.iter().find(|volume| volume.name == "haze").expect("there");
        assert_eq!(
            (haze.position, haze.shape, haze.density, haze.color, haze.falloff, haze.edge),
            (
                [-3.0, 0.5, 2.0],
                ZoneShape::Box { half_extents: [4.0, 2.0, 6.0], yaw: 0.0 },
                0.05,
                Some([0.3, 0.3, 0.35]),
                0.0,
                0.0
            )
        );
        let mut thick = read.fog_volumes.clone();
        thick[0].density = 2.0;
        assert!(cook(&thick).expect_err("too dense").to_string().contains("fog_volumes[0].density"));
        let crowded: Vec<ZoneFogVolume> = (0..=MAX_FOG_VOLUMES)
            .map(|index| ZoneFogVolume { name: format!("mist_{index}"), ..read.fog_volumes[0].clone() })
            .collect();
        assert!(cook(&crowded).expect_err("65").to_string().contains("`fog_volumes`"));
    }
}
