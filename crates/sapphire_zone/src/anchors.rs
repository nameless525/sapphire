//! A zone's grapple anchors (M6 A18): points a fighter in the air can grapple to and swing from.
//!
//! An anchor is a point, how far from it a grapple may start (`reach`, from the fighter's hands), and, if it
//! has one, a cone it may be grappled from (`facing`): about +Y, `yaw_degrees` from +Z, the side of the anchor
//! a grappler must be on, within `within_degrees` of that heading as seen from above. With no facing it is
//! grappled from any side.
//!
//! ```ron
//! anchors: [
//!     // Over the gap, grappled from its south side alone.
//!     (name: "gap", position: (-18.0, 6.0, 8.0), reach: 12.0, facing: Some((yaw_degrees: 0.0, within_degrees: 60.0))),
//! ],
//! ```
//!
//! **Simulation:** anchors cook into [`ZoneSimulation::anchors`](crate::ZoneSimulation::anchors), by ascending
//! ID, since a grapple is the controller's (`sapphire_gameplay::traversal`). The digest writes an anchors
//! section only for a zone that has one, so every zone without keeps its digest and its replays. A cook refuses
//! an anchor inside one of the zone's colliders (the pipeline's, which has them).

use bevy_reflect::Reflect;
use sapphire_core::Name;
use serde::{Deserialize, Serialize};

use crate::cooked::{ArchivedZoneSimulation, check_ids};
use crate::document::{ZoneError, check_distinct, check_finite, check_names, check_position};

/// The most anchors a zone may hold: a grapple's press weighs every one within its reach, by distance alone
/// before any cast.
pub const MAX_ANCHORS: usize = 64;
/// The longest reach an anchor may have, in metres.
pub const MAX_REACH: f32 = 20.0;
/// The shortest reach an anchor may have, in metres: under a capsule's height, a grapple has nowhere to swing.
pub const MIN_REACH: f32 = 2.0;

/// One grapple anchor of a zone (see the [module docs](self)).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct GrappleAnchor {
    /// Unique among the zone's anchors: its identity.
    pub name: String,
    /// The point a grapple's line holds, in metres.
    pub position: [f32; 3],
    /// How far from the point a grappler's hands may be when it presses, in metres.
    pub reach: f32,
    /// The side it's grappled from, if only one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub facing: Option<AnchorFacing>,
}

/// The cone an anchor is grappled from, seen from above (see the [module docs](self)).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct AnchorFacing {
    /// About +Y, in degrees; 0 is +Z: the way from the anchor toward where a grappler stands.
    pub yaw_degrees: f32,
    /// How far either side of that heading a grappler may be, in degrees: more than 0, at most 180.
    pub within_degrees: f32,
}

/// An anchor, cooked: see [`GrappleAnchor`]. Its numbers are the document's, copied: the simulation turns the
/// facing's degrees into a heading on its own pinned maths.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedAnchor {
    /// The name's hash ([`Name`]).
    pub id: u64,
    pub name: String,
    pub position: [f32; 3],
    pub reach: f32,
    /// `(yaw_degrees, within_degrees)`.
    pub facing: Option<[f32; 2]>,
}

impl ArchivedCookedAnchor {
    pub fn position(&self) -> [f32; 3] {
        self.position.each_ref().map(|value| value.to_native())
    }

    /// `(yaw_degrees, within_degrees)`, if it has a facing.
    pub fn facing(&self) -> Option<[f32; 2]> {
        self.facing.as_ref().map(|facing| facing.each_ref().map(|value| value.to_native()))
    }
}

/// Whether a document's anchors are some a cook can take, naming the field of what isn't.
pub(crate) fn check(anchors: &[GrappleAnchor]) -> Result<(), ZoneError> {
    check_count(anchors.len())?;
    check_names("anchors", anchors.iter().map(|anchor| anchor.name.as_str()))?;
    for (index, anchor) in anchors.iter().enumerate() {
        let invalid = |name: &str| {
            let field = format!("anchors[{index}].{name}");
            move |problem: String| ZoneError::invalid(field, problem)
        };
        check_position(anchor.position).map_err(invalid("position"))?;
        check_reach(anchor.reach).map_err(invalid("reach"))?;
        if let Some(facing) = anchor.facing {
            check_facing([facing.yaw_degrees, facing.within_degrees]).map_err(invalid("facing"))?;
        }
    }
    Ok(())
}

fn check_count(count: usize) -> Result<(), ZoneError> {
    if count > MAX_ANCHORS {
        let problem = format!("{count} anchors is more than the {MAX_ANCHORS} a zone may hold");
        return Err(ZoneError::invalid("anchors", problem));
    }
    Ok(())
}

fn check_reach(reach: f32) -> Result<(), String> {
    check_finite(reach)?;
    if !(MIN_REACH..=MAX_REACH).contains(&reach) {
        return Err(format!("{reach} m isn't from {MIN_REACH} to {MAX_REACH} m"));
    }
    Ok(())
}

fn check_facing([yaw, within]: [f32; 2]) -> Result<(), String> {
    check_finite(yaw).map_err(|problem| format!("its yaw: {problem}"))?;
    check_finite(within).map_err(|problem| format!("its cone: {problem}"))?;
    if !(within > 0.0 && within <= 180.0) {
        return Err(format!("a cone of {within}° either side isn't more than 0° and at most 180°"));
    }
    Ok(())
}

/// A checked document's anchors, cooked, by ascending ID.
pub(crate) fn cook(anchors: &[GrappleAnchor]) -> Result<Vec<CookedAnchor>, ZoneError> {
    let mut cooked: Vec<CookedAnchor> = anchors
        .iter()
        .map(|anchor| CookedAnchor {
            id: Name::new(&anchor.name).as_u64(),
            name: anchor.name.clone(),
            position: anchor.position,
            reach: anchor.reach,
            facing: anchor.facing.map(|facing| [facing.yaw_degrees, facing.within_degrees]),
        })
        .collect();
    cooked.sort_unstable_by_key(|anchor| anchor.id);
    check_distinct("anchors", &cooked, |entry| (entry.id, &entry.name))?;
    Ok(cooked)
}

/// Whether a cooked zone's anchors are ones a cook would write, whatever wrote them.
pub(crate) fn validate(simulation: &ArchivedZoneSimulation) -> Result<(), ZoneError> {
    let anchors = &simulation.anchors;
    check_count(anchors.len())?;
    check_ids("anchors", anchors.iter().map(|anchor| (anchor.id.to_native(), anchor.name.as_str())))?;
    for anchor in anchors.iter() {
        let invalid =
            |problem: String| ZoneError::invalid(format!("anchor `{}`", anchor.name.as_str()), problem);
        check_position(anchor.position()).map_err(invalid)?;
        check_reach(anchor.reach.to_native()).map_err(invalid)?;
        if let Some(facing) = anchor.facing() {
            check_facing(facing).map_err(invalid)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::{ZoneDocument, ZoneError};

    fn document(anchors: &str) -> Result<ZoneDocument, ZoneError> {
        ZoneDocument::from_ron(&format!(
            r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 32.0), anchors: [{anchors}]))"#
        ))
    }

    fn gap(more: &str) -> String {
        format!(r#"(name: "gap", position: (0.0, 6.0, 0.0), reach: 12.0{more})"#)
    }

    #[test]
    fn an_anchor_cooks_into_the_simulation_by_id_and_writes_no_facing_it_lacks() {
        let document = document(&format!(
            "{}, {}",
            gap(""),
            gap(", facing: Some((yaw_degrees: 90.0, within_degrees: 45.0))").replace("gap", "beam")
        ))
        .expect("a good document");
        let text = sapphire_serialize::to_ron(&document).expect("writes");
        assert_eq!(text.matches("facing").count(), 1, "{text}");
        let simulation = document.simulation().expect("cooks");
        let ids: Vec<u64> = simulation.anchors.iter().map(|anchor| anchor.id).collect();
        assert!(ids.windows(2).all(|pair| pair[0] < pair[1]), "by ascending ID: {ids:?}");
        let beam = simulation.anchors.iter().find(|anchor| anchor.name == "beam").expect("cooked");
        assert_eq!(beam.facing, Some([90.0, 45.0]));
    }

    #[test]
    fn a_bad_anchor_is_refused_by_its_field() {
        let cases = [
            (gap("").replace("reach: 12.0", "reach: 21.0"), "anchors[0].reach"),
            (gap("").replace("reach: 12.0", "reach: 1.0"), "anchors[0].reach"),
            (gap("").replace("(0.0, 6.0, 0.0)", "(1e9, 6.0, 0.0)"), "anchors[0].position"),
            (gap(", facing: Some((yaw_degrees: 0.0, within_degrees: 0.0))"), "anchors[0].facing"),
            (gap(", facing: Some((yaw_degrees: 0.0, within_degrees: 181.0))"), "anchors[0].facing"),
            (gap("").replace(r#""gap""#, r#""""#), "anchors[0].name"),
            (format!("{}, {}", gap(""), gap("")), "anchors[1].name"),
            (vec![gap(""); 65].join(", "), "anchors"),
        ];
        for (anchors, field) in cases {
            let message = document(&anchors).expect_err(field).to_string();
            assert!(message.contains(field), "`{message}` must name `{field}`");
        }
        let message = document(&gap(", swing: 1.0")).expect_err("unknown").to_string();
        assert!(message.contains("swing"), "{message}");
    }
}
