//! A zone's props (M7 D3b): crates and barrels that fall, are pushed and are knocked about, as rigid bodies of the
//! simulation.
//!
//! **A kind is described once**, in a document of its own, `<name>.prop.ron` ([`PropKind`], `content/props/`): the
//! mesh that's drawn, the shape the solver gives it, what it weighs, and what it's made of to the ear.
//!
//! ```ron
//! (
//!     type: "sapphire::zone::PropKind",
//!     version: 1,
//!     data: (
//!         mesh: "2b8f8a53-7d0e-4c51-9a39-6a0f3c1be7d4",
//!         shape: Box(half_extents: (0.4, 0.4, 0.4)),
//!         mass: 24.0,
//!         surface: Some("wood"),
//!     ),
//! )
//! ```
//!
//! **A zone says where they stand,** each by its name and its kind's path from the zone's folder, as an atmosphere
//! volume names its look:
//!
//! ```ron
//! props: [
//!     (name: "gate_crate", kind: "../../props/crate.prop.ron", position: (2.0, 0.4, -3.0), turn: 15.0),
//! ],
//! ```
//!
//! A prop has one frame: its `position` is its shape's middle, its middle of mass and its mesh's origin.
//!
//! **The cook writes each out flat,** so no kind reaches the runtime: what the solver needs in
//! [`ZoneSimulation::props`](crate::ZoneSimulation::props), and its mesh and surface in
//! [`ZonePresentation::props`](crate::ZonePresentation::props), one for each in the same order, by ascending ID. The
//! digest writes a section of the first only for a zone that has some, so every zone without keeps its digest and its
//! replays, and nothing of the second. A saved kind cooks every zone that names it again.
//!
//! **What's refused.** Here, by the document and by the cooked bytes alike: more than [`MAX_PROPS`], two with one name,
//! and a number the solver wouldn't take. By the pipeline, which has the zone's geometry: one that starts inside the
//! scenery or another prop, one with nothing under it, and a shape that doesn't fit its mesh.
//!
//! What they do from there is `sapphire_simulation::props`'.

use std::ops::RangeInclusive;

use bevy_reflect::Reflect;
use sapphire_core::Name;
use sapphire_math::Quat;
use sapphire_reflect::Versioned;
use sapphire_serialize::AssetId;
use serde::{Deserialize, Serialize};

use crate::cooked::{ArchivedZone, ArchivedZoneSimulation, check_ids};
use crate::document::{
    ZoneError, check_distinct, check_name, check_names, check_path, check_position, check_rotation,
    orientation,
};

/// The most props a zone may have, whole ones, and what a world with any has room for. How many shapes the ground
/// presentation asks has slots for is another number, `sapphire_colliders::GROUND_SLOTS`. A crate in a
/// pile touches some ten others, so what a step costs is a pile's to say, long before this is.
pub const MAX_PROPS: usize = 128;

/// The most parts that all of a zone's props have together, one of a single shape having one.
pub const MAX_PROP_PARTS: usize = 192;

/// What a kind's file name ends with.
pub const PROP_KIND_SUFFIX: &str = ".prop.ron";

/// The friction of rough wood, and the scenery's: a kind's that says none.
pub const FRICTION: f32 = 0.5;

/// What the solver takes, which `sapphire_simulation` holds to it.
pub const MASSES: RangeInclusive<f32> = 0.1..=1_000_000.0;

/// The least a kind weighs that isn't [`light`](PropKind::light), in kilograms. Someone who walks into one with the default
/// push force gives it 7.5 kg·m/s in a step, and so a lighter one would be knocked anew each step it's held against a
/// wall. Several at once, or one with a greater force, still do that to one a little heavier.
pub const LEAST_HEAVY: f32 = 10.0;
pub const FRICTIONS: RangeInclusive<f32> = 0.0..=100.0;
pub const RESTITUTIONS: RangeInclusive<f32> = 0.0..=1.0;
/// Half extents, half heights and radii, in metres.
pub const EXTENTS: RangeInclusive<f32> = 0.001..=100.0;

/// One prop of a zone (see the [module docs](self)).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct ZoneProp {
    /// Unique among the zone's props: its identity.
    pub name: String,
    /// Its kind's document, a path from the zone's folder.
    pub kind: String,
    /// Where its shape's middle starts, at rest, in metres.
    pub position: [f32; 3],
    /// Degrees about +Y, counter-clockwise seen from above.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub turn: f32,
    /// Degrees about the zone's X, Y and Z, in place of `turn`: see [`orientation`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<[f32; 3]>,
}

impl ZoneProp {
    /// Its `turn`, or its `rotation`, as the cook writes it: see [`orientation`].
    #[must_use]
    pub fn orientation(&self) -> Quat {
        orientation(self.turn, self.rotation)
    }
}

/// What a prop is to the solver, in its own frame.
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
pub enum PropShape {
    Box {
        half_extents: [f32; 3],
    },
    Sphere {
        radius: f32,
    },
    /// Along its own Y: the half height of its straight part, then the radius of its round ends. A barrel on its side is
    /// one turned over. One standing has to be a box, since a round end stands on a point.
    Capsule {
        half_height: f32,
        radius: f32,
    },
}

/// A kind of prop (see the [module docs](self)).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct PropKind {
    /// The assembly that's drawn, by its sidecar's ID, its origin at the middle of `shape`. The cook holds the two to
    /// each other.
    pub mesh: AssetId,
    pub shape: PropShape,
    /// In kilograms, spread evenly through `shape`: one of [`MASSES`], and [`LEAST_HEAVY`] or more unless it's `light`.
    pub mass: f32,
    /// A character walks through it and kicks it aside, where a heavy one stops them and is stood on.
    #[serde(default, skip_serializing_if = "crate::document::is_false")]
    pub light: bool,
    /// One of [`FRICTIONS`]. Of two that touch it's the geometric mean.
    #[serde(default = "friction", skip_serializing_if = "is_friction")]
    pub friction: f32,
    /// How much of its speed a bounce gives back: one of [`RESTITUTIONS`].
    #[serde(default, skip_serializing_if = "is_zero")]
    pub restitution: f32,
    /// What it's made of to the ear, by the names a zone's [`surfaces`](crate::surfaces) give their kinds of ground: what
    /// a knock sounds like, and a foot on it. None plays a cue's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<String>,
}

fn friction() -> f32 {
    FRICTION
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde's `skip_serializing_if` passes a reference")]
fn is_friction(value: &f32) -> bool {
    *value == FRICTION
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde's `skip_serializing_if` passes a reference")]
fn is_zero(value: &f32) -> bool {
    *value == 0.0
}

impl Versioned for PropKind {
    /// 1: M7 D3b.
    const VERSION: u32 = 1;
}

impl PropKind {
    /// Reads a kind from RON text and checks it.
    pub fn from_ron(text: &str) -> Result<Self, ZoneError> {
        let kind: Self = sapphire_serialize::from_ron(text).map_err(Box::new)?;
        kind.check()?;
        Ok(kind)
    }

    /// Whether it's one the solver takes and that behaves as a prop should, naming the field of what isn't.
    pub fn check(&self) -> Result<(), ZoneError> {
        let body = Body {
            shape: self.shape,
            mass: self.mass,
            friction: self.friction,
            restitution: self.restitution,
        };
        body.check().map_err(|(field, problem)| ZoneError::invalid(field, problem))?;
        if !self.light && self.mass < LEAST_HEAVY {
            let problem = format!(
                "{} kg is too little for a prop that stops who walks into it, which weighs {LEAST_HEAVY} kg or more: \
                 give it that, or make it `light: true`, to be kicked aside",
                self.mass
            );
            return Err(ZoneError::invalid("mass", problem));
        }
        check_surface(self.surface.as_deref()).map_err(|problem| ZoneError::invalid("surface", problem))
    }
}

/// A prop as the simulation takes it.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedProp {
    /// The name's hash ([`Name`]).
    pub id: u64,
    pub name: String,
    pub position: [f32; 3],
    /// A unit quaternion, x first.
    pub rotation: [f32; 4],
    pub shape: PropShape,
    pub mass: f32,
    pub light: bool,
    pub friction: f32,
    pub restitution: f32,
}

/// What only presentation reads of a prop.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedPropLook {
    /// The [`CookedProp`]'s.
    pub id: u64,
    pub mesh: AssetId,
    pub surface: Option<String>,
}

impl ArchivedCookedProp {
    pub fn position(&self) -> [f32; 3] {
        self.position.each_ref().map(|value| value.to_native())
    }

    pub fn rotation(&self) -> [f32; 4] {
        self.rotation.each_ref().map(|value| value.to_native())
    }

    pub fn shape(&self) -> PropShape {
        match &self.shape {
            ArchivedPropShape::Box { half_extents } => {
                PropShape::Box { half_extents: half_extents.each_ref().map(|value| value.to_native()) }
            }
            ArchivedPropShape::Sphere { radius } => PropShape::Sphere { radius: radius.to_native() },
            ArchivedPropShape::Capsule { half_height, radius } => {
                PropShape::Capsule { half_height: half_height.to_native(), radius: radius.to_native() }
            }
        }
    }
}

/// What the solver has a range for: the same check for a kind and for cooked bytes.
struct Body {
    shape: PropShape,
    mass: f32,
    friction: f32,
    restitution: f32,
}

impl Body {
    /// What's wrong, after the field it's wrong in.
    fn check(&self) -> Result<(), (&'static str, String)> {
        let within = |field, value: f32, range: &RangeInclusive<f32>, unit| {
            if range.contains(&value) {
                Ok(())
            } else {
                Err((field, format!("{value} isn't from {} to {}{unit}", range.start(), range.end())))
            }
        };
        let extents: &[f32] = match &self.shape {
            PropShape::Box { half_extents } => half_extents,
            PropShape::Sphere { radius } => &[*radius],
            PropShape::Capsule { half_height, radius } => &[*half_height, *radius],
        };
        for &extent in extents {
            within("shape", extent, &EXTENTS, " m")?;
        }
        within("mass", self.mass, &MASSES, " kg")?;
        within("friction", self.friction, &FRICTIONS, "")?;
        within("restitution", self.restitution, &RESTITUTIONS, "")
    }
}

fn check_surface(surface: Option<&str>) -> Result<(), String> {
    surface.map_or(Ok(()), check_name)
}

fn check_count(count: usize) -> Result<(), ZoneError> {
    if count > MAX_PROPS {
        let problem = format!("{count} props is more than the {MAX_PROPS} a zone has room for");
        return Err(ZoneError::invalid("props", problem));
    }
    Ok(())
}

/// Whether a document's props are some a cook can take, whatever their kinds say, naming the field of what isn't.
pub(crate) fn check(props: &[ZoneProp]) -> Result<(), ZoneError> {
    check_count(props.len())?;
    check_names("props", props.iter().map(|prop| prop.name.as_str()))?;
    for (index, prop) in props.iter().enumerate() {
        let invalid = |field: &'static str| {
            move |problem: String| {
                ZoneError::invalid(
                    format!("props[{index}].{field}"),
                    format!("prop `{}`: {problem}", prop.name),
                )
            }
        };
        check_path(&prop.kind).map_err(invalid("kind"))?;
        check_position(prop.position).map_err(invalid("position"))?;
        if !prop.turn.is_finite() {
            return Err(invalid("turn")(format!("{} isn't finite", prop.turn)));
        }
        check_rotation(prop.turn, prop.rotation).map_err(invalid("rotation"))?;
    }
    Ok(())
}

/// Every kind the props name, by path, each once in the order first named, with the index of that prop.
pub(crate) fn kinds(props: &[ZoneProp]) -> Vec<(usize, &str)> {
    let mut kinds: Vec<(usize, &str)> = Vec::new();
    for (index, prop) in props.iter().enumerate() {
        if !kinds.iter().any(|&(_, kind)| kind == prop.kind) {
            kinds.push((index, &prop.kind));
        }
    }
    kinds
}

/// A checked document's props, both halves cooked, by ascending ID. `read` is each of [`kinds`], in its order.
pub(crate) fn cook(
    props: &[ZoneProp],
    read: &[PropKind],
) -> Result<(Vec<CookedProp>, Vec<CookedPropLook>), ZoneError> {
    let named = kinds(props);
    if named.len() != read.len() {
        let problem =
            format!("it names {} kinds, each a document to read, and got {}", named.len(), read.len());
        return Err(ZoneError::invalid("props", problem));
    }
    for (&(index, path), kind) in named.iter().zip(read) {
        kind.check().map_err(|error| {
            let problem = format!("prop `{}`: {path}: {error}", props[index].name);
            ZoneError::invalid(format!("props[{index}].kind"), problem)
        })?;
    }
    let mut cooked: Vec<(CookedProp, CookedPropLook)> = props
        .iter()
        .map(|prop| {
            let kind = named.iter().position(|&(_, path)| path == prop.kind).expect("each is named");
            let PropKind { mesh, shape, mass, light, friction, restitution, surface } = read[kind].clone();
            let id = Name::new(&prop.name).as_u64();
            let body = CookedProp {
                id,
                name: prop.name.clone(),
                position: prop.position,
                rotation: prop.orientation().to_array(),
                shape,
                mass,
                light,
                friction,
                restitution,
            };
            (body, CookedPropLook { id, mesh, surface })
        })
        .collect();
    cooked.sort_unstable_by_key(|(prop, _)| prop.id);
    let (cooked, looks): (Vec<_>, Vec<_>) = cooked.into_iter().unzip();
    check_distinct("props", &cooked, |prop: &CookedProp| (prop.id, &prop.name))?;
    Ok((cooked, looks))
}

/// Whether a cooked zone's props are ones a cook would write, whatever wrote them.
pub(crate) fn validate(simulation: &ArchivedZoneSimulation) -> Result<(), ZoneError> {
    let props = &simulation.props;
    check_count(props.len())?;
    check_ids("props", props.iter().map(|prop| (prop.id.to_native(), prop.name.as_str())))?;
    for prop in props.iter() {
        let invalid = |problem: String| ZoneError::invalid(format!("prop `{}`", prop.name.as_str()), problem);
        check_position(prop.position()).map_err(invalid)?;
        let rotation = prop.rotation();
        let length: f32 = rotation.iter().map(|value| value * value).sum();
        // As near as a cook's turn comes to a unit.
        if !(length - 1.0).abs().le(&1.0e-4) {
            return Err(invalid(format!("{rotation:?} isn't a turn")));
        }
        let body = Body {
            shape: prop.shape(),
            mass: prop.mass.to_native(),
            friction: prop.friction.to_native(),
            restitution: prop.restitution.to_native(),
        };
        body.check().map_err(|(field, problem)| invalid(format!("{field}: {problem}")))?;
    }
    Ok(())
}

/// Whether each has one look, in the simulation's order.
pub(crate) fn validate_looks(zone: &ArchivedZone) -> Result<(), ZoneError> {
    let (props, looks) = (&zone.simulation.props, &zone.presentation.props);
    if props.len() != looks.len() {
        let problem = format!("{} looks for {} props", looks.len(), props.len());
        return Err(ZoneError::invalid("props", problem));
    }
    for (prop, look) in props.iter().zip(looks.iter()) {
        let invalid = |problem: String| ZoneError::invalid(format!("prop `{}`", prop.name.as_str()), problem);
        if look.id != prop.id {
            return Err(invalid("its look is another's".to_owned()));
        }
        check_surface(look.surface.as_deref()).map_err(invalid)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ZoneDocument;

    fn document(version: u32, props: &str) -> Result<ZoneDocument, ZoneError> {
        ZoneDocument::from_ron(&format!(
            r#"(type: "sapphire::zone::ZoneDocument", version: {version}, data: (grid: (cell_size: 32.0), props: [{props}]))"#
        ))
    }

    fn placed(name: &str, more: &str) -> String {
        format!(r#"(name: "{name}", kind: "../../props/crate.prop.ron", position: (1.0, 0.4, 2.0){more})"#)
    }

    fn kind(more: &str) -> Result<PropKind, ZoneError> {
        PropKind::from_ron(&format!(
            r#"(type: "sapphire::zone::PropKind", version: 1, data: (
                mesh: "e94f690f-38e2-4630-aeb3-4d34d06fc233", shape: Box(half_extents: (0.4, 0.4, 0.4)), mass: 24.0{more}))"#
        ))
    }

    #[test]
    fn a_kind_says_only_what_differs_and_writes_only_that() {
        let plain = kind("").expect("reads");
        assert_eq!((plain.light, plain.friction, plain.restitution), (false, FRICTION, 0.0));
        let text = sapphire_serialize::to_ron(&plain).expect("writes");
        for left_out in ["light", "friction", "restitution", "surface"] {
            assert!(!text.contains(left_out), "{text}");
        }
        let told =
            kind(r#", light: true, friction: 0.7, restitution: 0.2, surface: Some("wood")"#).expect("reads");
        assert_eq!((told.light, told.friction, told.restitution), (true, 0.7, 0.2));
        assert_eq!(told.surface.as_deref(), Some("wood"));
    }

    #[test]
    fn a_kind_the_solver_wouldnt_take_is_refused_by_its_field() {
        for (more, field) in [
            (", friction: 101.0", "friction"),
            (", friction: -0.1", "friction"),
            (", restitution: 1.1", "restitution"),
            (r#", surface: Some("")"#, "surface"),
        ] {
            let message = kind(more).expect_err(field).to_string();
            assert!(message.contains(&format!("`{field}`")), "{message}");
        }
        let good = kind("").expect("reads");
        for mass in [0.09, 1_000_001.0, f32::NAN, f32::INFINITY] {
            let message = PropKind { mass, ..good.clone() }.check().expect_err("a mass").to_string();
            assert!(message.contains("`mass`") && message.contains("0.1 to 1000000 kg"), "{message}");
        }
        let weighs = |mass, light| PropKind { mass, light, ..good.clone() }.check();
        let message = weighs(9.9, false).expect_err("too little to stand in anyone's way").to_string();
        assert!(
            ["`mass`", "9.9 kg", "10 kg", "light: true"].iter().all(|has| message.contains(has)),
            "{message}"
        );
        weighs(10.0, false).expect("heavy enough");
        weighs(0.1, true).expect("as light as one can be");
        for shape in [
            PropShape::Box { half_extents: [0.4, 0.0, 0.4] },
            PropShape::Box { half_extents: [0.4, 0.4, 101.0] },
            PropShape::Sphere { radius: f32::NAN },
            PropShape::Capsule { half_height: -1.0, radius: 0.3 },
            PropShape::Capsule { half_height: 1.0, radius: 101.0 },
        ] {
            let message = PropKind { shape, ..good.clone() }.check().expect_err("a shape").to_string();
            assert!(message.contains("`shape`"), "{shape:?}: {message}");
        }
    }

    #[test]
    fn a_bad_prop_is_refused_by_its_field_and_its_name() {
        let cases = [
            (placed("a", "").replace("../../props", "/props"), "props[0].kind"),
            (placed("a", "").replace("1.0, 0.4, 2.0", "1e9, 0.4, 2.0"), "props[0].position"),
            (placed("a", ", turn: inf"), "props[0].turn"),
            (placed("a", ", turn: 5.0, rotation: Some((0.0, 1.0, 0.0))"), "props[0].rotation"),
        ];
        for (props, field) in cases {
            let message = document(3, &props).expect_err(field).to_string();
            assert!(
                message.contains(field) && message.contains("prop `a`"),
                "`{message}` must name `{field}`"
            );
        }
        let twice = document(3, &format!("{}, {}", placed("a", ""), placed("a", ""))).expect_err("two");
        assert!(twice.to_string().contains("props[1].name") && twice.to_string().contains("`a`"), "{twice}");
        let crowd: Vec<String> = (0..=MAX_PROPS).map(|index| placed(&format!("crate_{index}"), "")).collect();
        assert!(document(3, &crowd[..MAX_PROPS].join(", ")).is_ok(), "as many as there's room for");
        let message = document(3, &crowd.join(", ")).expect_err("a crowd").to_string();
        assert!(message.contains("129 props is more than the 128"), "{message}");
    }

    /// Each kind is one file, read once however many props name it, and a document that has some isn't the
    /// simulation's to read without them.
    #[test]
    fn a_zone_needs_each_kind_it_names_once() {
        let ball = placed("c", "").replace("crate.prop", "ball.prop");
        let document =
            document(3, &[placed("a", ""), ball, placed("b", ", turn: 90.0")].join(", ")).expect("reads");
        assert_eq!(document.prop_kinds(), ["../../props/crate.prop.ron", "../../props/ball.prop.ron"]);
        let message = document.simulation().expect_err("no kinds").to_string();
        assert!(message.contains("2 kinds") && message.contains("got 0"), "{message}");
        let crated = kind("").expect("reads");
        let ball =
            PropKind { shape: PropShape::Sphere { radius: 0.2 }, mass: 2.0, light: true, ..crated.clone() };
        let (simulation, looks) = document.simulation_with(&[crated, ball.clone()]).expect("cooks");
        let shapes: Vec<(&str, PropShape)> =
            simulation.props.iter().map(|prop| (prop.name.as_str(), prop.shape)).collect();
        assert!(shapes.contains(&("c", ball.shape)) && shapes.len() == 3, "{shapes:?}");
        assert!(looks.iter().zip(&simulation.props).all(|(look, prop)| look.id == prop.id));
        // A kind made in code is held to the same as one read.
        let bad = PropKind { mass: 0.0, ..ball };
        let message = document.simulation_with(&[bad.clone(), bad]).expect_err("weighs nothing").to_string();
        assert!(message.contains("props[0].kind") && message.contains("prop `a`"), "{message}");
        assert!(message.contains("crate.prop.ron") && message.contains("mass"), "{message}");
    }

    /// A document at version 2 or 1 reads as one with no props, and one with none writes no list.
    #[test]
    fn an_older_document_reads_with_no_props() {
        for version in [1, 2, 3] {
            let read = document(version, "").expect("reads");
            assert!(read.props.is_empty());
            assert!(!sapphire_serialize::to_ron(&read).expect("writes").contains("props"));
        }
        assert!(document(4, "").is_err(), "one from later isn't guessed at");
    }
}
