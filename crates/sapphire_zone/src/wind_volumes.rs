//! A zone's wind volumes (M6 Y1b): spheres of local air a level designer places, a draught down a canyon, a vortex
//! over a clearing, a burst at a vent, as presentation alone.
//!
//! Each is one of the wind field's three kinds (`sapphire_look::wind::WindVolume`, M6 Y1), and maps one to one onto
//! its constructor, so a volume cooked here is the volume the field's own code would build at the same place:
//!
//! - `Directional(velocity: ...)`: a draught blowing `velocity` everywhere inside it (`WindVolume::directional`);
//! - `Vortex(axis: ..., speed: ..., inflow: ...)`: air turning about `axis` through its centre at `speed` at its
//!   radius, drawn in toward the axis at `inflow` (`WindVolume::vortex`); a zero axis with an inflow is a sink;
//! - `Burst(speed: ...)`: air blowing outward from its centre at `speed` at its radius (`WindVolume::burst`).
//!
//! ```ron
//! wind_volumes: [
//!     (id: "c2a90e14", name: "canyon_draught", position: (40.0, 6.0, -12.0), shape: Sphere(radius: 18.0), kind: Directional(velocity: (2.5, 0.0, -1.0))),
//!     (id: "7f13b8d2", name: "clearing_eddy", position: (-6.0, 2.0, 30.0), shape: Sphere(radius: 9.0), falloff: 0.3, kind: Vortex(axis: (0.0, 1.0, 0.0), speed: 2.0, inflow: 0.4)),
//! ],
//! ```
//!
//! **Spheres alone:** the field's volume is a centre and a radius in the renderer's fixed 832-byte wind buffer, so
//! a wind volume's `shape` is a [`ZoneShape::Sphere`], and a box or an ellipsoid is refused by its field (spec
//! §5.21, "One volume shape"). Its edge eases out over `falloff` of its radius (0.5, the constructors', when left
//! out). A zone holds at most [`MAX_WIND_VOLUMES`], the most the field and any tier's readers take, so a zone's
//! volumes are all candidates at once: the stage installs them all as its look comes on and the field keeps the
//! tier's strongest for their distance from the camera each frame.
//!
//! **Presentation only:** volumes cook into [`ZonePresentation::wind_volumes`](crate::ZonePresentation), by
//! ascending ID, which no digest reads, so placing them moves no replay.

use bevy_reflect::Reflect;
use sapphire_core::Name;
use serde::{Deserialize, Serialize};

use crate::cooked::{ArchivedZonePresentation, check_ids};
use crate::document::{ZoneError, check_distinct, check_finite, check_names, check_position};
use crate::shape::ZoneShape;

/// The most wind volumes a zone may hold: the wind field's most (`sapphire_look::wind::MAX_WIND_VOLUMES`), which a
/// pipeline test holds equal to it. The desktops' CPU readers take all eight and the phones' four, the field keeping
/// a tier's nearest and strongest each frame.
pub const MAX_WIND_VOLUMES: usize = 8;
/// Maximum magnitude of each directional component, swirl or radial speed, in metres per second.
/// Even eight overlapping volumes stay within f32 range when the renderer squares their combined
/// reach. One second at this speed covers the distance from the origin to the zone's coordinate limit.
pub const MAX_WIND_SPEED: f32 = crate::grid::MAX_COORDINATE;
/// The least radius a wind volume may have, in metres: the field's least (`sapphire_look::wind::MIN_VOLUME_RADIUS`),
/// which a pipeline test holds equal to it. A smaller one would resolve as this, so it isn't what was placed.
pub const MIN_WIND_RADIUS: f32 = 0.01;
/// The share of its radius a volume's edge eases out over when its document gives none: the field's constructors',
/// which a pipeline test holds equal to them.
pub const DEFAULT_WIND_FALLOFF: f32 = 0.5;

/// One wind volume of a zone (see the [module docs](self)).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct ZoneWindVolume {
    /// Unique among the zone's IDs: what an editor selects it by (the [`ids`](crate::ids) module), whatever its
    /// name says.
    #[serde(default)]
    pub id: String,
    /// Unique among the zone's wind volumes: what the cooked volume is (its [`Name`] hash).
    pub name: String,
    /// Its centre, in metres.
    pub position: [f32; 3],
    /// A [`ZoneShape::Sphere`] of at least [`MIN_WIND_RADIUS`]; any other shape is refused.
    pub shape: ZoneShape,
    /// The share of its radius its edge eases out over, 0 (hard) to 1 (from its centre).
    #[serde(default = "default_falloff", skip_serializing_if = "is_default_falloff")]
    pub falloff: f32,
    pub kind: WindKind,
}

fn default_falloff() -> f32 {
    DEFAULT_WIND_FALLOFF
}

#[allow(clippy::trivially_copy_pass_by_ref, reason = "serde's `skip_serializing_if` passes a reference")]
fn is_default_falloff(value: &f32) -> bool {
    *value == DEFAULT_WIND_FALLOFF
}

/// What a wind volume's air does, and how strongly (see the [module docs](self)): the same plain value in the
/// document and in the cooked zone.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Serialize,
    Deserialize,
    Reflect,
    rkyv::Archive,
    rkyv::Serialize,
    rkyv::Deserialize,
)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
#[rkyv(derive(Debug))]
pub enum WindKind {
    /// A draught blowing `velocity` everywhere inside it, in the global wind's units.
    Directional { velocity: [f32; 3] },
    /// A vortex about `axis` through its centre, turning at `speed` at its radius by the right-hand rule about the
    /// axis (negative turns the other way), drawing air in toward the axis at `inflow` (negative pushes it out).
    /// Only the axis's direction counts; a zero axis makes it a sink about its centre, which needs an inflow.
    Vortex {
        axis: [f32; 3],
        speed: f32,
        #[serde(default, skip_serializing_if = "is_zero")]
        inflow: f32,
    },
    /// A burst blowing outward from its centre at `speed` at its radius (negative draws in).
    Burst { speed: f32 },
}

#[allow(clippy::trivially_copy_pass_by_ref, reason = "serde's `skip_serializing_if` passes a reference")]
fn is_zero(value: &f32) -> bool {
    *value == 0.0
}

fn check_speed(value: f32) -> Result<(), String> {
    check_finite(value)?;
    if value.abs() > MAX_WIND_SPEED {
        return Err(format!("{value} exceeds the wind speed limit of ±{MAX_WIND_SPEED} m/s"));
    }
    Ok(())
}

impl WindKind {
    /// Whether its strengths are ones the field takes, or the name of the one that isn't and what's wrong with it:
    /// each within the speed limit, a vortex's axis a direction or zero, and a vortex with a zero axis
    /// drawing air in or out.
    pub fn check(&self) -> Result<(), (&'static str, String)> {
        match *self {
            Self::Directional { velocity } => {
                velocity.into_iter().try_for_each(check_speed).map_err(|problem| ("velocity", problem))?;
            }
            Self::Vortex { axis, speed, inflow } => {
                check_vector(axis).map_err(|problem| ("axis", problem))?;
                check_speed(speed).map_err(|problem| ("speed", problem))?;
                check_speed(inflow).map_err(|problem| ("inflow", problem))?;
                // As the field normalizes it (`normalize_or_zero`): a squared length that is finite and not zero
                // is a direction.
                let length = axis.iter().map(|v| v * v).sum::<f32>();
                if !length.is_finite() {
                    return Err(("axis", format!("{axis:?} is too long to take a direction from")));
                }
                if length == 0.0 && inflow == 0.0 {
                    return Err((
                        "axis",
                        "a vortex with no axis and no inflow blows nothing: give it an axis to turn about, or an \
                         inflow to make it a sink"
                            .to_owned(),
                    ));
                }
            }
            Self::Burst { speed } => check_speed(speed).map_err(|problem| ("speed", problem))?,
        }
        Ok(())
    }
}

impl ArchivedWindKind {
    #[must_use]
    pub fn to_native(&self) -> WindKind {
        match self {
            Self::Directional { velocity } => {
                WindKind::Directional { velocity: velocity.each_ref().map(|v| v.to_native()) }
            }
            Self::Vortex { axis, speed, inflow } => WindKind::Vortex {
                axis: axis.each_ref().map(|v| v.to_native()),
                speed: speed.to_native(),
                inflow: inflow.to_native(),
            },
            Self::Burst { speed } => WindKind::Burst { speed: speed.to_native() },
        }
    }
}

fn check_vector(vector: [f32; 3]) -> Result<(), String> {
    if vector.iter().all(|v| v.is_finite()) { Ok(()) } else { Err(format!("{vector:?} isn't finite")) }
}

/// A wind volume, cooked: see [`ZoneWindVolume`]. Its shape is its radius, as the field's is.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedWindVolume {
    /// The name's hash ([`Name`]).
    pub id: u64,
    pub name: String,
    /// Its centre, in the zone's space.
    pub position: [f32; 3],
    pub radius: f32,
    pub falloff: f32,
    pub kind: WindKind,
}

impl ArchivedCookedWindVolume {
    /// Its centre, in the zone's space.
    #[must_use]
    pub fn position(&self) -> [f32; 3] {
        self.position.each_ref().map(|v| v.to_native())
    }
}

/// Whether a document's wind volumes are some a cook can take, naming the field of what isn't.
pub(crate) fn check(volumes: &[ZoneWindVolume]) -> Result<(), ZoneError> {
    check_count(volumes.len())?;
    check_names("wind_volumes", volumes.iter().map(|volume| volume.name.as_str()))?;
    for (index, volume) in volumes.iter().enumerate() {
        let invalid = |name: &str| {
            let field = format!("wind_volumes[{index}].{name}");
            move |problem: String| ZoneError::invalid(field, problem)
        };
        check_position(volume.position).map_err(invalid("position"))?;
        check_radius(&volume.shape).map_err(invalid("shape"))?;
        check_falloff(volume.falloff).map_err(invalid("falloff"))?;
        volume.kind.check().map_err(|(field, problem)| {
            ZoneError::invalid(format!("wind_volumes[{index}].kind.{field}"), problem)
        })?;
    }
    Ok(())
}

fn check_count(count: usize) -> Result<(), ZoneError> {
    if count > MAX_WIND_VOLUMES {
        let problem = format!(
            "{count} wind volumes is more than the {MAX_WIND_VOLUMES} a zone may hold, the most the wind field takes"
        );
        return Err(ZoneError::invalid("wind_volumes", problem));
    }
    Ok(())
}

/// A sphere's radius, or why the shape isn't one a wind volume may have.
fn check_radius(shape: &ZoneShape) -> Result<f32, String> {
    let ZoneShape::Sphere { radius } = *shape else {
        return Err("wind volumes are spheres, the wind field's one shape: give it a `Sphere(radius: ...)` \
                    (spec §5.21, \"One volume shape\")"
            .to_owned());
    };
    shape.check()?;
    if radius < MIN_WIND_RADIUS {
        return Err(format!("radius {radius} m is under the {MIN_WIND_RADIUS} m the wind field takes"));
    }
    Ok(radius)
}

fn check_falloff(falloff: f32) -> Result<(), String> {
    if falloff.is_finite() && (0.0..=1.0).contains(&falloff) {
        Ok(())
    } else {
        Err(format!("{falloff} isn't from 0 to 1"))
    }
}

/// A checked document's wind volumes, cooked by ascending ID.
pub(crate) fn cook(volumes: &[ZoneWindVolume]) -> Result<Vec<CookedWindVolume>, ZoneError> {
    check(volumes)?;
    let mut cooked = volumes
        .iter()
        .enumerate()
        .map(|(index, volume)| {
            let radius = check_radius(&volume.shape)
                .map_err(|problem| ZoneError::invalid(format!("wind_volumes[{index}].shape"), problem))?;
            Ok(CookedWindVolume {
                id: Name::new(&volume.name).as_u64(),
                name: volume.name.clone(),
                position: volume.position,
                radius,
                falloff: volume.falloff,
                kind: volume.kind,
            })
        })
        .collect::<Result<Vec<_>, ZoneError>>()?;
    cooked.sort_unstable_by_key(|volume| volume.id);
    check_distinct("wind_volumes", &cooked, |volume| (volume.id, &volume.name))?;
    Ok(cooked)
}

/// Whether a cooked zone's wind volumes are ones a cook would write, whatever wrote them: at most
/// [`MAX_WIND_VOLUMES`], by ascending ID, each good.
pub(crate) fn validate(presentation: &ArchivedZonePresentation) -> Result<(), ZoneError> {
    let volumes = &presentation.wind_volumes;
    check_count(volumes.len())?;
    check_ids("wind_volumes", volumes.iter().map(|volume| (volume.id.to_native(), volume.name.as_str())))?;
    for volume in volumes.iter() {
        let invalid =
            |problem: String| ZoneError::invalid(format!("wind volume `{}`", volume.name.as_str()), problem);
        check_position(volume.position()).map_err(invalid)?;
        check_radius(&ZoneShape::Sphere { radius: volume.radius.to_native() }).map_err(invalid)?;
        check_falloff(volume.falloff.to_native()).map_err(invalid)?;
        volume
            .kind
            .to_native()
            .check()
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
            r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 32.0), wind_volumes: [{volumes}]))"#
        ))
    }

    fn entry(name: &str, shape: &str, more: &str, kind: &str) -> String {
        format!(
            r#"(id: "{name}", name: "{name}", position: (4.0, 1.0, -6.0), shape: {shape}{more}, kind: {kind})"#
        )
    }

    fn draught(more: &str) -> String {
        entry("draught", "Sphere(radius: 6.0)", more, "Directional(velocity: (1.5, 0.0, -0.5))")
    }

    #[test]
    fn a_volume_takes_its_defaults_and_writes_only_what_it_sets() {
        let eddy = entry("eddy", "Sphere(radius: 3.0)", "", "Vortex(axis: (0.0, 2.0, 0.0), speed: 2.0)");
        let read = document(&format!("{}, {eddy}", draught(""))).expect("a good document");
        assert_eq!(read.wind_volumes[0].falloff, DEFAULT_WIND_FALLOFF);
        assert_eq!(
            read.wind_volumes[1].kind,
            WindKind::Vortex { axis: [0.0, 2.0, 0.0], speed: 2.0, inflow: 0.0 }
        );
        let text = sapphire_serialize::to_ron(&read).expect("writes");
        assert!(!text.contains("falloff") && !text.contains("inflow"), "{text}");
        assert_eq!(ZoneDocument::from_ron(&text).expect("reads back"), read);
        let hard = document(&draught(", falloff: 0.0")).expect("a hard edge");
        assert_eq!(hard.wind_volumes[0].falloff, 0.0);
        let sink = entry(
            "sink",
            "Sphere(radius: 3.0)",
            "",
            "Vortex(axis: (0.0, 0.0, 0.0), speed: 0.0, inflow: 1.0)",
        );
        assert!(document(&sink).is_ok(), "a zero axis drawing air in is a sink");
        let none = document("").expect("no wind volumes");
        assert!(none.wind_volumes.is_empty());
        assert!(!sapphire_serialize::to_ron(&none).expect("writes").contains("wind_volumes"));
    }

    /// Every refusal names its field, in the document's check (which the cook and `check` run too).
    #[test]
    fn a_bad_volume_is_refused_by_its_field() {
        let vortex = |axis: &str, speed: &str, inflow: &str| {
            let kind = format!("Vortex(axis: {axis}, speed: {speed}, inflow: {inflow})");
            entry("eddy", "Sphere(radius: 3.0)", "", &kind)
        };
        let cases = [
            (
                draught("").replace("Sphere(radius: 6.0)", "Box(half_extents: (2.0, 2.0, 2.0))"),
                "wind_volumes[0].shape",
                "spheres",
            ),
            (
                draught("").replace("Sphere(radius: 6.0)", "Ellipsoid(radii: (2.0, 1.0, 2.0), yaw: 10.0)"),
                "wind_volumes[0].shape",
                "spheres",
            ),
            (
                draught("").replace("radius: 6.0", "radius: 0.005"),
                "wind_volumes[0].shape",
                "under the 0.01 m",
            ),
            (draught("").replace("radius: 6.0", "radius: inf"), "wind_volumes[0].shape", ""),
            (draught("").replace("radius: 6.0", "radius: NaN"), "wind_volumes[0].shape", ""),
            (draught(", falloff: 1.5"), "wind_volumes[0].falloff", "from 0 to 1"),
            (draught(", falloff: -0.1"), "wind_volumes[0].falloff", "from 0 to 1"),
            (draught(", falloff: NaN"), "wind_volumes[0].falloff", ""),
            (draught("").replace("(4.0, 1.0, -6.0)", "(4.0, NaN, -6.0)"), "wind_volumes[0].position", ""),
            (
                draught("").replace("(1.5, 0.0, -0.5)", "(1.5, inf, -0.5)"),
                "wind_volumes[0].kind.velocity",
                "",
            ),
            (vortex("(0.0, 0.0, 0.0)", "2.0", "0.0"), "wind_volumes[0].kind.axis", "blows nothing"),
            (vortex("(0.0, 1e30, 0.0)", "2.0", "0.0"), "wind_volumes[0].kind.axis", "too long"),
            (vortex("(0.0, 1.0, 0.0)", "NaN", "0.0"), "wind_volumes[0].kind.speed", ""),
            (vortex("(0.0, 1.0, 0.0)", "1.0", "inf"), "wind_volumes[0].kind.inflow", ""),
            (entry("vent", "Sphere(radius: 2.0)", "", "Burst(speed: NaN)"), "wind_volumes[0].kind.speed", ""),
            (
                format!("{}, {}", draught(""), draught("").replace(r#"id: "draught""#, r#"id: "other""#)),
                "wind_volumes[1].name",
                "earlier",
            ),
            (
                format!("{}, {}", draught(""), draught("").replace(r#"name: "draught""#, r#"name: "other""#)),
                "wind_volumes[1].id",
                "ID of `wind_volumes[0]`",
            ),
        ];
        for (volumes, field, says) in cases {
            let message = document(&volumes).expect_err(field).to_string();
            assert!(
                message.contains(field) && message.contains(says),
                "`{message}` must name `{field}` ({says})"
            );
        }
        let message = document(&draught(", gust: 1.0")).expect_err("unknown").to_string();
        assert!(message.contains("gust"), "{message}");
        let crowded: Vec<String> = (0..=MAX_WIND_VOLUMES)
            .map(|index| draught("").replace("draught", &format!("draught_{index}")))
            .collect();
        assert!(document(&crowded[..MAX_WIND_VOLUMES].join(", ")).is_ok(), "eight fit");
        let message = document(&crowded.join(", ")).expect_err("nine").to_string();
        assert!(message.contains("`wind_volumes`") && message.contains("more than the 8"), "{message}");
    }

    #[test]
    fn wind_limits_apply_to_signed_speeds_in_documents_and_archives() {
        let mut source = document(&draught("")).expect("valid");
        let mut zone = source.cook(crate::ZoneGeometry::default()).expect("cooks");
        for kind in [
            WindKind::Directional { velocity: [1e20, 0.0, 0.0] },
            WindKind::Burst { speed: -1e20 },
            WindKind::Vortex { axis: [0.0, 1.0, 0.0], speed: 1e20, inflow: 0.0 },
            WindKind::Vortex { axis: [0.0, 1.0, 0.0], speed: 0.0, inflow: -1e20 },
        ] {
            source.wind_volumes[0].kind = kind;
            assert!(source.check().is_err());
            zone.presentation.wind_volumes[0].kind = kind;
            assert!(crate::Zone::read(&zone.to_cooked().expect("writes")).is_err());
        }
        source.wind_volumes[0].kind = WindKind::Burst { speed: -MAX_WIND_SPEED };
        let zone = source.cook(crate::ZoneGeometry::default()).expect("negative burst");
        crate::Zone::read(&zone.to_cooked().expect("writes")).expect("reads");
    }

    /// The cook writes each volume's radius and kind as placed, by ascending ID, and refuses what the check refuses.
    #[test]
    fn volumes_cook_by_ascending_id_as_placed() {
        let eddy = entry(
            "eddy",
            "Sphere(radius: 3.0)",
            ", falloff: 0.25",
            "Vortex(axis: (0.0, 1.0, 0.0), speed: 2.0, inflow: 0.3)",
        );
        let vent = entry("vent", "Sphere(radius: 2.0)", "", "Burst(speed: 1.5)");
        let read = document(&format!("{}, {eddy}, {vent}", draught(""))).expect("a good document");
        let cooked = cook(&read.wind_volumes).expect("cooks");
        assert!(cooked.windows(2).all(|pair| pair[0].id < pair[1].id), "by ascending ID");
        let eddy = cooked.iter().find(|volume| volume.name == "eddy").expect("there");
        assert_eq!(
            (eddy.position, eddy.radius, eddy.falloff, eddy.kind),
            (
                [4.0, 1.0, -6.0],
                3.0,
                0.25,
                WindKind::Vortex { axis: [0.0, 1.0, 0.0], speed: 2.0, inflow: 0.3 }
            )
        );
        let mut boxed = read.wind_volumes.clone();
        boxed[0].shape = ZoneShape::Box { half_extents: [1.0; 3], yaw: 0.0 };
        let message = cook(&boxed).expect_err("a box").to_string();
        assert!(message.contains("wind_volumes[0].shape") && message.contains("spheres"), "{message}");
        let crowded = vec![read.wind_volumes[0].clone(); MAX_WIND_VOLUMES + 1];
        assert!(cook(&crowded).expect_err("nine").to_string().contains("`wind_volumes`"));
    }
}
