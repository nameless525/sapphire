//! A move that catches somebody (M7 I6): the rows of an `.enemy.ron`'s `grabs`, compiled against the kind's moves.
//!
//! ```ron
//! grabs: [(
//!     // The move whose touch catches: a hitbox of it that has no `attack`.
//!     move: "seize",
//!     // What plays while it holds, and as it lets go.
//!     holds: "seize_hold",
//!     lets_go: "seize_lost",
//!     // How long it holds at most, and what each press of dodge by whoever is held takes off that.
//!     ticks: 90, press: 15,
//!     // It catches this near, in metres across the ground, and who gets further than `past` is out.
//!     reach: 1.1, past: 1.4,
//!     // How long nobody catches them, or anyone of their party, once it's over.
//!     spares: 120,
//! )],
//! ```
//!
//! **The cooked kind doesn't hold them,** as it doesn't its script, so a kind without any cooks the bytes it always
//! has and no recording made against one is refused. Whoever sets up a fight reads them from the document and hands
//! them to the simulation beside the kind's mind (`sapphire_gameplay`'s `Simulation::set_grabs`), whose
//! `tables_hash` holds them from then on.

use std::collections::BTreeSet;

use bevy_reflect::Reflect;
use sapphire_core::Name;
use sapphire_reflect::SerdeName;
use serde::{Deserialize, Serialize};

use crate::document::{MoveDocument, MoveSetDocument, ReactionsDocument};
use crate::enemy::{EnemyError, invalid};

/// Most moves of one kind that catch.
pub const MAX_GRABS: usize = 8;

/// One move that catches, as a person writes it: one row of a kind's `grabs`.
#[derive(Reflect, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GrabDocument {
    /// The move whose touch catches.
    #[serde(rename = "move")]
    #[reflect(@SerdeName("move"))]
    pub catches: String,
    /// The move that plays while it holds.
    pub holds: String,
    /// The move that plays as it lets go.
    pub lets_go: String,
    /// The most ticks it holds.
    pub ticks: u32,
    /// How near it catches, in metres across the ground.
    pub reach: f32,
    /// How far whoever is held gets before they're free, in metres across the ground, or above or below. Over `reach`.
    /// Nobody is caught higher or lower than this either.
    pub past: f32,
    /// The ticks that each press of dodge takes off. None: pressing it does nothing.
    pub press: u32,
    /// The ticks that nobody catches whoever was held, or anyone of their party, after it's over, by any row of any
    /// kind. At least one, or two who take turns would have them for good.
    pub spares: u32,
}

/// A [`GrabDocument`] that was checked against its kind's moves, with their names as the simulation asks for them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GrabDef {
    pub catches: Name,
    pub holds: Name,
    pub lets_go: Name,
    pub ticks: u32,
    pub reach: f32,
    pub past: f32,
    pub press: u32,
    pub spares: u32,
}

/// Checks `rows` against `moves`, naming the field that's wrong.
///
/// What plays while it holds means that somebody is held, so it's no other row's and nothing else of any row, and no
/// blow, press or ledge starts it: a rule that finds it playing with nobody held knows which move lets go. It lasts
/// longer than the grab can, or it would end first and whoever holds would stand there with somebody by the wrist.
pub(crate) fn compile(rows: &[GrabDocument], moves: &MoveSetDocument) -> Result<Vec<GrabDef>, EnemyError> {
    if rows.len() > MAX_GRABS {
        return Err(invalid("grabs", format!("{} of them, past the limit of {MAX_GRABS}", rows.len())));
    }
    let mut catches = BTreeSet::new();
    let mut holds = BTreeSet::new();
    for (index, row) in rows.iter().enumerate() {
        if !catches.insert(row.catches.as_str()) {
            return Err(invalid(
                format!("grabs[{index}].move"),
                format!("`{}` is another row's", row.catches),
            ));
        }
        if !holds.insert(row.holds.as_str()) {
            return Err(invalid(
                format!("grabs[{index}].holds"),
                format!("`{}` is another row's", row.holds),
            ));
        }
    }
    let defs = rows.iter().enumerate().map(|(index, row)| {
        let field = |name: &str| format!("grabs[{index}].{name}");
        let find = |name: &str, wanted: &str| -> Result<&MoveDocument, EnemyError> {
            let found = moves.moves.iter().find(|mv| mv.name == wanted);
            found.ok_or_else(|| invalid(field(name), format!("its moves have no `{wanted}`")))
        };
        let (caught, held) = (find("move", &row.catches)?, find("holds", &row.holds)?);
        find("lets_go", &row.lets_go)?;
        for (name, wanted) in [("move", &row.catches), ("lets_go", &row.lets_go)] {
            if holds.contains(wanted.as_str()) {
                return Err(invalid(field(name), format!("`{wanted}` is what plays while a row holds")));
            }
        }
        if catches.contains(row.lets_go.as_str()) {
            let problem = format!("`{}` catches, so whoever let go would swing again", row.lets_go);
            return Err(invalid(field("lets_go"), problem));
        }
        if let Some(what) = starts_otherwise(moves, &row.holds) {
            let problem = format!("{what} starts `{}` too, with nobody held", row.holds);
            return Err(invalid(field("holds"), problem));
        }
        if caught.hitboxes.iter().all(|hitbox| hitbox.attack.is_some()) {
            let problem =
                format!("`{}` has no hitbox without an `attack`, so nothing of it catches", row.catches);
            return Err(invalid(field("move"), problem));
        }
        if row.ticks == 0 {
            return Err(invalid(field("ticks"), "it would be over as it began"));
        }
        let lasts = u64::from(held.startup) + u64::from(held.active) + u64::from(held.recovery);
        if lasts <= u64::from(row.ticks) {
            let problem = format!(
                "`{}` lasts {lasts} ticks, and has to outlast the {} it may hold",
                row.holds, row.ticks
            );
            return Err(invalid(field("holds"), problem));
        }
        if !(row.reach.is_finite() && row.reach > 0.0) {
            return Err(invalid(field("reach"), format!("{} isn't a length", row.reach)));
        }
        if !(row.past.is_finite() && row.past > row.reach) {
            let problem =
                format!("{} isn't over the `reach` of {}: nobody would stay caught", row.past, row.reach);
            return Err(invalid(field("past"), problem));
        }
        if row.spares == 0 {
            return Err(invalid(field("spares"), "another could catch them as they're let go"));
        }
        Ok(GrabDef {
            catches: Name::intern(&row.catches),
            holds: Name::intern(&row.holds),
            lets_go: Name::intern(&row.lets_go),
            ticks: row.ticks,
            reach: row.reach,
            past: row.past,
            press: row.press,
            spares: row.spares,
        })
    });
    defs.collect()
}

/// What but a grab starts the move `name`, if anything does.
fn starts_otherwise(moves: &MoveSetDocument, name: &str) -> Option<&'static str> {
    let is = |other: &Option<String>| other.as_deref() == Some(name);
    let reacts = moves.fighter.as_ref().is_some_and(|fighter| {
        let ReactionsDocument { light, medium, heavy, poise_break, defeat } = &fighter.reactions;
        [light, medium, heavy, poise_break, defeat].into_iter().any(is)
    });
    let cancels = moves.moves.iter().flat_map(|mv| &mv.cancels).flat_map(|cancel| &cancel.allow);
    let counters =
        moves.moves.iter().flat_map(|mv| &mv.perfect_dodge).filter_map(|dodge| dodge.counter.as_ref());
    let counters = counters.flat_map(|counter| &counter.allow);
    let pressed = moves.neutral.iter().chain(cancels).chain(counters).any(|allow| allow.target == name);
    let climbs = moves.traversal.as_ref().is_some_and(|traversal| {
        is(&traversal.vault)
            || is(&traversal.grapple)
            || traversal.mantles.iter().any(|mantle| mantle.target == name)
    });
    [(reacts, "a blow"), (pressed, "a press"), (climbs, "a ledge or an anchor")]
        .into_iter()
        .find_map(|(starts, what)| starts.then_some(what))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{AllowDocument, CounterDocument, MantleDocument, TraversalDocument};
    use crate::enemy::EnemyDocument;

    const SLICE: &str = include_str!("../test_content/slice.moves.ron");
    const ENEMY: &str = include_str!("../test_content/slice.enemy.ron");
    /// A move that catches and the two that follow, which no shipped kind has.
    const SEIZE: &str = include_str!("../test_content/seize.moves.ron");
    const ROW: &str = r#"        grabs: [(
            move: "seize", holds: "seize_hold", lets_go: "seize_lost",
            ticks: 90, reach: 1.1, past: 1.4, press: 15, spares: 120,
        )],
"#;

    fn moves() -> MoveSetDocument {
        let mut moves = MoveSetDocument::parse(SLICE).unwrap();
        let seize = MoveSetDocument::parse(SEIZE).unwrap();
        moves.intents.extend(seize.intents);
        moves.neutral.extend(seize.neutral);
        moves.moves.extend(seize.moves);
        moves
    }

    fn document() -> EnemyDocument {
        let text = ENEMY.replacen("        look: (", &format!("{ROW}        look: ("), 1);
        assert_ne!(text, ENEMY, "the test's kind has a look to put it before");
        EnemyDocument::parse(&text).expect("parses")
    }

    /// The document reads and writes them, and the kind it compiles to cooks the same bytes with them as without.
    #[test]
    fn a_kinds_grabs_read_and_leave_its_cooked_bytes_alone() {
        let (with, without) = (document(), EnemyDocument::parse(ENEMY).unwrap());
        let seize = GrabDef {
            catches: Name::new("seize"),
            holds: Name::new("seize_hold"),
            lets_go: Name::new("seize_lost"),
            ticks: 90,
            reach: 1.1,
            past: 1.4,
            press: 15,
            spares: 120,
        };
        assert_eq!(with.compile_grabs(&moves()).expect("good"), [seize]);
        assert_eq!(without.compile_grabs(&moves()).expect("none is good"), []);
        let written = sapphire_serialize::to_ron(&with).unwrap();
        assert_eq!(EnemyDocument::parse(&written).unwrap(), with);
        assert!(!sapphire_serialize::to_ron(&without).unwrap().contains("grabs"), "none isn't written");
        let cooked = |document: &EnemyDocument| document.compile(&moves()).unwrap().to_cooked().unwrap();
        assert_eq!(cooked(&with).as_slice(), cooked(&without).as_slice());
    }

    /// One bad row per check, which the cook refuses too: the message names the field.
    #[test]
    fn a_bad_row_names_the_field() {
        type Spoil = fn(&mut Vec<GrabDocument>, &mut MoveSetDocument);
        fn caught(moves: &mut MoveSetDocument) -> &mut MoveDocument {
            moves.moves.iter_mut().find(|mv| mv.name == "seize").unwrap()
        }
        let cases: &[(&str, Spoil)] = &[
            ("`grabs`", |rows, _| *rows = vec![rows[0].clone(); MAX_GRABS + 1]),
            ("`grabs[0].move`", |rows, _| rows[0].catches = "ghost".to_owned()),
            ("`grabs[0].holds`", |rows, _| rows[0].holds = "ghost".to_owned()),
            ("`grabs[0].lets_go`", |rows, _| rows[0].lets_go = "ghost".to_owned()),
            ("`grabs[0].lets_go`", |rows, _| rows[0].lets_go = rows[0].holds.clone()),
            ("`grabs[0].lets_go`", |rows, _| rows[0].lets_go = rows[0].catches.clone()),
            // Each lasts longer than that.
            ("`grabs[0].holds`", |rows, _| (rows[0].holds, rows[0].ticks) = ("dazed".to_owned(), 1)),
            ("`grabs[0].holds`", |rows, _| (rows[0].holds, rows[0].ticks) = ("heavy".to_owned(), 1)),
            ("`grabs[0].holds`", |rows, _| (rows[0].holds, rows[0].ticks) = ("light_2".to_owned(), 1)),
            ("`grabs[0].holds`", |_, moves| {
                let allow =
                    vec![AllowDocument { target: "seize_hold".to_owned(), ..moves.neutral[0].clone() }];
                let dodges = moves.moves.iter_mut().flat_map(|mv| &mut mv.perfect_dodge);
                dodges.last().unwrap().counter = Some(CounterDocument { ticks: 1, allow });
            }),
            ("`grabs[0].holds`", |_, moves| {
                let vault = Some("seize_hold".to_owned());
                moves.traversal = Some(TraversalDocument { vault, ..TraversalDocument::default() });
            }),
            ("`grabs[0].holds`", |_, moves| {
                let grapple = Some("seize_hold".to_owned());
                moves.traversal = Some(TraversalDocument { grapple, ..TraversalDocument::default() });
            }),
            ("`grabs[0].holds`", |_, moves| {
                let mantles = vec![MantleDocument { target: "seize_hold".to_owned(), up_to: 1.0 }];
                moves.traversal = Some(TraversalDocument { mantles, ..TraversalDocument::default() });
            }),
            ("`grabs[0].holds`", |_, moves| {
                moves.fighter.as_mut().unwrap().reactions.defeat = Some("seize_hold".to_owned());
            }),
            // Another row's catch is no way to let go either.
            ("`grabs[0].lets_go`", |rows, moves| {
                for (name, other) in [("seize", "grip"), ("seize_hold", "grip_hold")] {
                    let found = moves.moves.iter().find(|mv| mv.name == name).unwrap();
                    let copy = MoveDocument { name: other.to_owned(), ..found.clone() };
                    moves.moves.push(copy);
                }
                rows[0].lets_go = "grip".to_owned();
                let (catches, holds) = ("grip".to_owned(), "grip_hold".to_owned());
                rows.push(GrabDocument {
                    catches,
                    holds,
                    lets_go: "seize_lost".to_owned(),
                    ..rows[0].clone()
                });
            }),
            ("`grabs[0].spares`", |rows, _| rows[0].spares = 0),
            ("`grabs[0].move`", |rows, _| rows[0].holds = rows[0].catches.clone()),
            ("`grabs[1].move`", |rows, _| {
                let again = GrabDocument { holds: "dazed".to_owned(), ..rows[0].clone() };
                rows.push(again);
            }),
            ("`grabs[1].holds`", |rows, _| {
                let again = GrabDocument { catches: "light_1".to_owned(), ..rows[0].clone() };
                rows.push(again);
            }),
            ("`grabs[0].move`", |rows, _| rows[0].catches = "light_1".to_owned()),
            ("`grabs[0].move`", |_, moves| caught(moves).hitboxes.clear()),
            ("`grabs[0].ticks`", |rows, _| rows[0].ticks = 0),
            ("`grabs[0].holds`", |rows, _| rows[0].ticks = 120),
            ("`grabs[0].reach`", |rows, _| rows[0].reach = 0.0),
            ("`grabs[0].reach`", |rows, _| rows[0].reach = f32::NAN),
            ("`grabs[0].past`", |rows, _| rows[0].past = rows[0].reach),
            ("`grabs[0].past`", |rows, _| rows[0].past = f32::INFINITY),
        ];
        for (index, (field, spoil)) in cases.iter().enumerate() {
            let (mut document, mut moves) = (document(), moves());
            spoil(&mut document.grabs, &mut moves);
            let error = document.compile_grabs(&moves).expect_err(field).to_string();
            assert!(error.contains(field), "case {index}, {field}: {error}");
            assert_eq!(document.compile(&moves).expect_err("the cook").to_string(), error);
        }
    }
}
