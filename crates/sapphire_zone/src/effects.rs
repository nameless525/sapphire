//! A zone's placed effects (M6 N9): ambience a level designer places, motes over a pond, steam at a vent, embers
//! over a brazier, each one of the world's effects that the world's own effects player plays while its place is
//! resident (`sapphire_world::effects`).
//!
//! ```ron
//! effects: [
//!     (id: "5b0e7a13", effect: "ember_drift", position: (3.2, 1.1, -20.0), looped: true),
//!     (id: "gate_dust", effect: "dust_puff", position: (3.4, 0.0, -18.0), turn: 90.0, hours: Some((from: 18.0, to: 6.0))),
//! ]
//! ```
//!
//! **By name:** `effect` names an effect of the world's library (the compiled-in one,
//! `sapphire_vfx::EffectLibrary::default_effects`, until a zone names a library of its own), which the player looks up
//! as it places it: one the library doesn't have plays nothing and is counted. **Residency:** each cooks into the cell
//! its position falls in, or the backdrop (`backdrop: true`), and plays while that place is active: the world's
//! streamer places it with its cell's meshes and lights and stops it as the cell goes, what it has already put out
//! playing out. A `looped` one starts again each time it ends, for ambience; one that isn't plays once each time its
//! place comes in. `hours` is a window of the day's hours, as a sound's ([`Hours`]): outside it none starts, and one
//! playing is stopped as the window closes. It turns by `turn` or `rotation`, as a placement does
//! ([`orientation`]).
//!
//! **Presentation only:** effects cook into [`ZonePresentation::effects`](crate::ZonePresentation), which no digest
//! reads, so placing them moves no replay.

use std::ops::Range;

use bevy_reflect::Reflect;
use serde::{Deserialize, Serialize};

use crate::cooked::ArchivedZonePresentation;
use crate::document::{
    ZoneError, check_finite, check_name, check_position, check_rotation, is_false, orientation,
};
use crate::sounds::{ArchivedHours, Hours};

/// The most effects a zone may place. What plays at once is the world's budget's (`VfxBudget::max_effects`): only
/// those of the active places are asked for, and one past the budget is counted, not played.
pub const MAX_EFFECTS: usize = 4096;

/// One effect a zone places (see the [module docs](self)).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone"]
#[serde(deny_unknown_fields)]
pub struct EffectPlacement {
    /// Unique among the zone's IDs: what an editor selects it by (the [`ids`](crate::ids) module).
    #[serde(default)]
    pub id: String,
    /// The effect, by its name in the world's library.
    pub effect: String,
    /// Where it plays, in metres: its emitters' sources are about it.
    pub position: [f32; 3],
    /// Degrees about +Y, counter-clockwise seen from above.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub turn: f32,
    /// Degrees about the zone's X, Y and Z, in place of `turn`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation: Option<[f32; 3]>,
    /// The hours it plays in; all day when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hours: Option<Hours>,
    /// Starts again each time it ends, while its place is active and its hours hold.
    #[serde(default, skip_serializing_if = "is_false")]
    pub looped: bool,
    /// Plays for as long as the zone does, in no cell.
    #[serde(default, skip_serializing_if = "is_false")]
    pub backdrop: bool,
}

#[allow(clippy::trivially_copy_pass_by_ref, reason = "serde's `skip_serializing_if` passes a reference")]
fn is_zero(value: &f32) -> bool {
    *value == 0.0
}

/// A placed effect, cooked: see [`EffectPlacement`].
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedEffect {
    /// Its place: its cell's index in [`ZonePresentation::cells`](crate::ZonePresentation), or none for the
    /// backdrop.
    pub cell: Option<u32>,
    /// The effect's name in the world's library.
    pub effect: String,
    /// In the zone's space.
    pub position: [f32; 3],
    /// A unit quaternion, `[x, y, z, w]`.
    pub rotation: [f32; 4],
    pub hours: Option<Hours>,
    pub looped: bool,
}

impl ArchivedCookedEffect {
    /// Its place: its cell's index, or none for the backdrop.
    #[must_use]
    pub fn cell(&self) -> Option<u32> {
        self.cell.as_ref().map(|cell| cell.to_native())
    }

    /// In the zone's space.
    #[must_use]
    pub fn position(&self) -> [f32; 3] {
        self.position.each_ref().map(|v| v.to_native())
    }

    /// A unit quaternion, `[x, y, z, w]`.
    #[must_use]
    pub fn rotation(&self) -> [f32; 4] {
        self.rotation.each_ref().map(|v| v.to_native())
    }

    #[must_use]
    pub fn hours(&self) -> Option<Hours> {
        self.hours.as_ref().map(ArchivedHours::to_native)
    }
}

impl ArchivedZonePresentation {
    /// The range of [`Self::effects`] placed in a place: a cell by its index in [`Self::cells`], or the backdrop
    /// with none. They lie in order of their places, the backdrop's first, as the read checks.
    #[must_use]
    pub fn effects_of(&self, cell: Option<u32>) -> Range<usize> {
        let effects = self.effects.as_slice();
        let start = effects.partition_point(|effect| effect.cell() < cell);
        let end = start + effects[start..].partition_point(|effect| effect.cell() == cell);
        start..end
    }
}

/// Whether a document's effects are some a cook can take, naming the field of what isn't.
pub(crate) fn check(effects: &[EffectPlacement]) -> Result<(), ZoneError> {
    check_count(effects.len())?;
    for (index, placed) in effects.iter().enumerate() {
        let invalid = |name: &str| {
            let field = format!("effects[{index}].{name}");
            move |problem: String| ZoneError::invalid(field, problem)
        };
        check_name(&placed.effect).map_err(invalid("effect"))?;
        check_position(placed.position).map_err(invalid("position"))?;
        check_finite(placed.turn).map_err(invalid("turn"))?;
        check_rotation(placed.turn, placed.rotation).map_err(invalid("rotation"))?;
        placed.hours.map_or(Ok(()), Hours::check).map_err(invalid("hours"))?;
    }
    Ok(())
}

fn check_count(count: usize) -> Result<(), ZoneError> {
    if count > MAX_EFFECTS {
        let problem = format!("{count} effects is more than the {MAX_EFFECTS} a zone may place");
        return Err(ZoneError::invalid("effects", problem));
    }
    Ok(())
}

impl EffectPlacement {
    /// Its `turn`, or its `rotation`, as the cook writes it: see [`orientation`].
    #[must_use]
    pub fn orientation(&self) -> glam::Quat {
        orientation(self.turn, self.rotation)
    }

    /// Cooked into the place whose index `cell` gives, none for the backdrop.
    pub(crate) fn cooked(&self, cell: Option<u32>) -> CookedEffect {
        CookedEffect {
            cell,
            effect: self.effect.clone(),
            position: self.position,
            rotation: self.orientation().to_array(),
            hours: self.hours,
            looped: self.looped,
        }
    }
}

/// Whether a cooked zone's effects are ones a cook would write, whatever wrote them: at most [`MAX_EFFECTS`], in
/// order of their places with the backdrop's first, each in a place the zone has and, in a cell, inside it, each
/// good.
pub(crate) fn validate(presentation: &ArchivedZonePresentation) -> Result<(), ZoneError> {
    let effects = &presentation.effects;
    check_count(effects.len())?;
    let grid = presentation.grid();
    let mut previous = None;
    for (index, effect) in effects.iter().enumerate() {
        let invalid = |problem: String| ZoneError::invalid(format!("effect {index}"), problem);
        let cell = effect.cell();
        if index > 0 && cell < previous {
            return Err(invalid("out of its place's order".to_owned()));
        }
        previous = cell;
        check_name(effect.effect.as_str()).map_err(invalid)?;
        let position = effect.position();
        check_position(position).map_err(invalid)?;
        match cell {
            None if presentation.backdrop.is_none() => {
                return Err(invalid("is in the backdrop, and the zone has none".to_owned()));
            }
            None => {}
            Some(cell) => {
                let Some(held) = presentation.cells.get(cell as usize) else {
                    return Err(invalid(format!(
                        "is in cell {cell}, and the zone has {}",
                        presentation.cells.len()
                    )));
                };
                if grid.cell_of(position) != held.coord() {
                    return Err(invalid("lies outside its cell".to_owned()));
                }
            }
        }
        let rotation = effect.rotation();
        let length = rotation.iter().map(|v| v * v).sum::<f32>();
        if !length.is_finite() || (length - 1.0).abs() > 1e-3 {
            return Err(invalid(format!("rotation {rotation:?} isn't unit length")));
        }
        effect.hours().map_or(Ok(()), Hours::check).map_err(invalid)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{IdList, ZoneDocument};

    fn document(effects: &str) -> Result<ZoneDocument, ZoneError> {
        ZoneDocument::from_ron(&format!(
            r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 32.0), effects: [{effects}]))"#
        ))
    }

    fn embers(more: &str) -> String {
        format!(r#"(id: "embers", effect: "ember_drift", position: (4.0, 1.0, -6.0){more})"#)
    }

    /// A placement takes its defaults and writes only what it sets; a zone with none writes no `effects`.
    #[test]
    fn a_placement_takes_its_defaults_and_writes_only_what_it_sets() {
        let read = document(&embers("")).expect("a good document");
        let placed = &read.effects[0];
        let defaults = (placed.turn, placed.rotation, placed.hours, placed.looped, placed.backdrop);
        assert_eq!(defaults, (0.0, None, None, false, false));
        let text = sapphire_serialize::to_ron(&read).expect("writes");
        for absent in ["turn", "rotation", "hours", "looped", "backdrop"] {
            assert!(!text.contains(absent), "{absent} in {text}");
        }
        assert_eq!(ZoneDocument::from_ron(&text).expect("reads back"), read);
        let full = embers(", turn: 45.0, hours: Some((from: 18.0, to: 6.0)), looped: true, backdrop: true");
        let full = document(&full).expect("a good document");
        assert_eq!(full.effects[0].hours, Some(Hours { from: 18.0, to: 6.0 }));
        assert!(full.effects[0].looped && full.effects[0].backdrop);
        let none = document("").expect("no effects");
        assert!(!sapphire_serialize::to_ron(&none).expect("writes").contains("effects"));
        assert_eq!(read.find_id("embers"), Some((IdList::Effects, 0)), "an ID among the zone's");
    }

    /// Every refusal names its field, in the document's check (which the cook and `check` run too).
    #[test]
    fn a_bad_placement_is_refused_by_its_field() {
        let cases = [
            (embers("").replace(r#""ember_drift""#, r#""""#), "effects[0].effect", "empty"),
            (embers("").replace("(4.0, 1.0, -6.0)", "(4.0, NaN, -6.0)"), "effects[0].position", ""),
            (embers("").replace("(4.0, 1.0, -6.0)", "(4.0, 1.0, 1e9)"), "effects[0].position", "past"),
            (embers(", turn: inf"), "effects[0].turn", "finite"),
            (
                embers(", turn: 10.0, rotation: Some((0.0, 10.0, 0.0))"),
                "effects[0].rotation",
                "one or the other",
            ),
            (embers(", hours: Some((from: 6.0, to: 6.0))"), "effects[0].hours", "no window"),
            (embers(", hours: Some((from: 6.0, to: 25.0))"), "effects[0].hours", "up to 24"),
            (format!("{}, {}", embers(""), embers("")), "effects[1].id", "ID of `effects[0]`"),
        ];
        for (effects, field, says) in cases {
            let message = document(&effects).expect_err(field).to_string();
            assert!(
                message.contains(field) && message.contains(says),
                "`{message}` must name `{field}` ({says})"
            );
        }
        let message = document(&embers(", sound: 1.0")).expect_err("unknown").to_string();
        assert!(message.contains("sound"), "{message}");
        let crowded = vec![
            EffectPlacement { effect: "embers".to_owned(), ..EffectPlacement::default() };
            MAX_EFFECTS + 1
        ];
        let message = check(&crowded).expect_err("too many").to_string();
        assert!(message.contains("`effects`") && message.contains("more than the 4096"), "{message}");
    }
}
