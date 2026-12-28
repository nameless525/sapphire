//! Scenarios as plain data (M3 B2; its own crate since M6 T21): the `content/scenarios/<name>.scenario.ron`
//! document, [`ScenarioDocument`], and the checks that need nothing outside it ([`ScenarioDocument::check`]).
//!
//! ```ron
//! (
//!     type: "sapphire::gameplay::ScenarioDocument",
//!     version: 1,
//!     data: (
//!         about: "the player at the proving ground's cart yard, where three waves come at it",
//!         max_actors: 8,
//!         colliders: "content/zones/proving_ground/proving_ground.colliders.ron",
//!         zone: Some("content/zones/proving_ground/proving_ground.zone.ron"),
//!         encounters: ["content/zones/proving_ground/cart_yard.encounter.ron"],
//!         moves: ["content/combat/player/player.moves.ron", "content/combat/enemy/warrior.moves.ron"],
//!         enemies: ["content/combat/enemy/warrior.enemy.ron"],
//!         cast: [(moves: "player", at: "player_start", faction: 1, soft_lock: true)],
//!     ),
//! )
//! ```
//!
//! It owns the document's shape and its own checks, and nothing else. What a scenario means is
//! `sapphire_gameplay::replay::document`'s, which re-exports these types: how `build.rs` compiles in each
//! scenario and what it names, how a simulation is set up from one, and the checks that need this build's
//! documents (`ScenarioReads`). The document lives here, beneath physics, so the editor's document set
//! (`sapphire_document`) can read and write scenarios while the content tool, which links that set, links no
//! collision library (`xtask/layers.toml`'s `[cooker]`). Its type path stays `sapphire::gameplay`, so every
//! committed document reads as it did.
//!
//! **A kind's name** is its file's, before `.moves.ron` for a set of moves or `.enemy.ron` for a kind of enemy
//! ([`kind_of`]): what a cast member's `moves` and a zone's spawner's `spawns` say, and a name both have means the
//! kind of enemy. **Where someone stands:**
//! `at` is one of the zone's spawners or checkpoints, in a scenario that has a zone, and otherwise one of the
//! arena's spawn points (`player`, `enemy`, `crowd_0`...).

use bevy_reflect::Reflect;
use sapphire_reflect::Versioned;
use serde::{Deserialize, Serialize};

/// How many sides a cast member's `faction` can name, from 1; 0 is on nobody's side. Gameplay's
/// `Faction::COUNT`, which a test there holds this to.
pub const FACTIONS: u8 = 16;

/// The maximum number of members accepted by gameplay's party.
pub const PARTY_SLOTS: usize = 3;

/// What's wrong with a scenario's document, by the field.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("`{field}`: {problem}")]
pub struct DocumentError {
    /// The field, as a path into the document: `cast[1].moves`.
    pub field: String,
    /// What's wrong with it.
    pub problem: String,
}

fn invalid(field: impl Into<String>, problem: impl Into<String>) -> DocumentError {
    DocumentError { field: field.into(), problem: problem.into() }
}

/// A kind's name, from its document's path: see the [crate docs](crate).
#[must_use]
pub fn kind_of(document: &str) -> &str {
    let file = document.rsplit('/').next().unwrap_or(document);
    file.strip_suffix(".moves.ron").or_else(|| file.strip_suffix(".enemy.ron")).unwrap_or(file)
}

/// A scenario document (see the [crate docs](crate)).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::gameplay"]
#[serde(deny_unknown_fields)]
pub struct ScenarioDocument {
    /// A line on what it holds, for listings.
    pub about: String,
    /// What a new recording seeds with. A replay keeps its own.
    #[serde(default = "default_seed")]
    pub seed: u64,
    /// The pool a new recording makes.
    pub max_actors: u32,
    /// Its collision world: a `.colliders.ron`, from the repository's root. If its zone names colliders, these
    /// must be those. A scenario on a zone code builds names none: the zone brings its own.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub colliders: String,
    /// A `.zone.ron`, from the repository's root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone: Option<String>,
    /// A zone code builds rather than a document (M5 B5), by the name its builder goes by: see
    /// `sapphire_gameplay::replay::document`'s module docs. It brings its own colliders, encounters and navmesh, so the
    /// scenario names no `colliders`, `zone`, `encounters` or `cleared`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub built: Option<String>,
    /// The `.encounter.ron`s the zone lists, from the repository's root.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub encounters: Vec<String>,
    /// Those of `encounters` fought before it starts, as a save says (see `sapphire_gameplay::replay::document`'s
    /// module docs).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cleared: Vec<String>,
    /// The documents its move sets come from, from the repository's root, in the order they're added.
    pub moves: Vec<String>,
    /// Its kinds of enemy: `.enemy.ron`s, from the repository's root, each on one of `moves`. Those its zone's
    /// encounters spawn needn't be here (see `sapphire_gameplay::replay::document`'s module docs).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub enemies: Vec<String>,
    /// Who stands there at the start, in spawn order.
    pub cast: Vec<CastMember>,
    /// Makes some of the cast a party.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub party: Option<CastParty>,
    /// Each of the cast aims its warps at the next, round the ring.
    #[serde(default)]
    pub warps_round: bool,
    /// The zones a trip can go to (M3 W4, G1), `.zone.ron`s from the repository's root, each put on the shelf in this
    /// order: see `sapphire_gameplay::replay::document`'s module docs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shelf: Vec<String>,
    /// The timelines a run can play, `.timeline.ron`s from the repository's root, loaded first and in this order (M3
    /// G1): see `sapphire_gameplay::replay::document`'s module docs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub timelines: Vec<String>,
    /// The dialogues a run can open, `.dialogue.ron`s from the repository's root, loaded in this order (M3 G1).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dialogues: Vec<String>,
    /// The flag registry `dialogues` cook against, a `.ron` from the repository's root: the game's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flags: Option<String>,
}

fn default_seed() -> u64 {
    7
}

impl Versioned for ScenarioDocument {
    /// 1: M3 B2.
    const VERSION: u32 = 1;
}

/// Someone a scenario starts with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::gameplay"]
#[serde(deny_unknown_fields)]
pub struct CastMember {
    /// A kind's name, a set of moves' or a kind of enemy's: see the [crate docs](crate).
    pub moves: String,
    /// Where they stand: see the [crate docs](crate).
    pub at: String,
    /// Their side. 0, the default, is against everyone.
    #[serde(default)]
    pub faction: u8,
    /// They choose a target as a player does, and a zone's triggers watch them.
    #[serde(default)]
    pub soft_lock: bool,
    /// They think for themselves, as a kind of enemy.
    #[serde(default)]
    pub brain: bool,
    /// A jump from standing waits out its preparation (`Simulation::prepare_standing_jump`), as the arena's
    /// player's does.
    #[serde(default)]
    pub standing_jump: bool,
    /// The playable kind they draw as (M5 C8): its `.playable.ron`'s name, before that suffix, which has to
    /// play `moves`. Left out, a game draws them as its own default kind. Presentation: no step reads it or
    /// anything its document holds, and no checksum holds it (a body a fight binds takes its numbers from the
    /// fight's own code, M5 Z3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playable: Option<String>,
}

/// The cast's party, by places in the cast. Slot zero leads, since zone starts,
/// travel and the default input track all refer to the first cast member.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::gameplay"]
#[serde(deny_unknown_fields)]
pub struct CastParty {
    pub members: Vec<usize>,
    pub swap_cooldown: u32,
    pub rest: u32,
}

impl ScenarioDocument {
    /// Repository-relative document paths and the fields naming them, for the replay build.
    /// A cast member names a kind, whose path is already in the moves or enemies.
    pub fn references(&self) -> impl Iterator<Item = (&'static str, &str)> {
        let single = [
            ("colliders", (!self.colliders.is_empty()).then_some(self.colliders.as_str())),
            ("zone", self.zone.as_deref()),
            ("flags", self.flags.as_deref()),
        ];
        let lists = [
            ("encounters", &self.encounters),
            ("cleared", &self.cleared),
            ("moves", &self.moves),
            ("enemies", &self.enemies),
            ("shelf", &self.shelf),
            ("timelines", &self.timelines),
            ("dialogues", &self.dialogues),
        ];
        single.into_iter().filter_map(|(field, path)| Some((field, path?))).chain(
            lists.into_iter().flat_map(|(field, paths)| paths.iter().map(move |path| (field, path.as_str()))),
        )
    }

    /// Checks everything that needs nothing outside the document, naming the field. What needs a build's
    /// documents (that a zone `shelf` names has a copy of its cook there, that what it names is held) is
    /// gameplay's (`ScenarioReads::check_held`).
    pub fn check(&self) -> Result<(), DocumentError> {
        if self.about.is_empty() {
            return Err(invalid("about", "say what it holds"));
        }
        if self.max_actors == 0 {
            return Err(invalid("max_actors", "there's nobody for it to hold"));
        }
        if self.moves.is_empty() {
            return Err(invalid("moves", "a fight has moves"));
        }
        if self.cast.is_empty() {
            return Err(invalid("cast", "input has to have someone to drive"));
        }
        if self.cast.len() > self.max_actors as usize {
            return Err(invalid("max_actors", "the actor pool must hold the starting cast"));
        }
        for (field, value) in [("built", &self.built), ("zone", &self.zone), ("flags", &self.flags)] {
            if value.as_ref().is_some_and(|name| name.trim().is_empty()) {
                return Err(invalid(field, "supply a name or omit the field"));
            }
        }
        for (field, paths) in [
            ("moves", &self.moves),
            ("enemies", &self.enemies),
            ("shelf", &self.shelf),
            ("dialogues", &self.dialogues),
            ("timelines", &self.timelines),
            ("encounters", &self.encounters),
            ("cleared", &self.cleared),
        ] {
            for (index, path) in paths.iter().enumerate() {
                if path.trim().is_empty() {
                    return Err(invalid(format!("{field}[{index}]"), "supply a path"));
                }
                if matches!(field, "encounters" | "cleared") && paths[..index].contains(path) {
                    return Err(invalid(format!("{field}[{index}]"), "this encounter is already listed"));
                }
            }
        }
        match (&self.built, self.colliders.trim().is_empty()) {
            (Some(_), false) => return Err(invalid("colliders", "a zone code builds brings its own")),
            (None, true) => {
                return Err(invalid(
                    "colliders",
                    "a fight stands on a `.colliders.ron`, or on a zone code builds",
                ));
            }
            _ => {}
        }
        if self.built.is_some()
            && (self.zone.is_some() || !self.encounters.is_empty() || !self.cleared.is_empty())
        {
            let problem = "a zone code builds is the scenario's zone, with its own encounters: name no `zone`, \
                           `encounters` or `cleared`";
            return Err(invalid("built", problem));
        }
        if self.zone.is_none() && !self.encounters.is_empty() {
            return Err(invalid("encounters", "an encounter stands in a zone, and this has none"));
        }
        for (index, path) in self.cleared.iter().enumerate() {
            if !self.encounters.contains(path) {
                return Err(invalid(format!("cleared[{index}]"), "that isn't one of `encounters`"));
            }
        }
        for (index, member) in self.cast.iter().enumerate() {
            if member.at.trim().is_empty() {
                return Err(invalid(format!("cast[{index}].at"), "name a spawn point"));
            }
            if member.moves.trim().is_empty() {
                return Err(invalid(format!("cast[{index}].moves"), "name a kind"));
            }
            let is_enemy = self.enemies.iter().any(|path| kind_of(path) == member.moves);
            if !is_enemy && !self.moves.iter().any(|path| kind_of(path) == member.moves) {
                let problem = format!("`{}` isn't one of `moves` or `enemies`", member.moves);
                return Err(invalid(format!("cast[{index}].moves"), problem));
            }
            if member.brain && !is_enemy {
                let problem = format!("`{}` isn't one of `enemies`, so it has no brain", member.moves);
                return Err(invalid(format!("cast[{index}].brain"), problem));
            }
            if member.faction > FACTIONS {
                return Err(invalid(format!("cast[{index}].faction"), "that's no side"));
            }
        }
        if !self.shelf.is_empty() && self.zone.is_none() && self.built.is_none() {
            return Err(invalid("shelf", "a trip goes from a zone, and this has none"));
        }
        if !self.dialogues.is_empty() && self.flags.is_none() {
            return Err(invalid("flags", "its dialogues cook against a flag registry, and it names none"));
        }
        if let Some(party) = &self.party {
            if party.members.first() != Some(&0) {
                return Err(invalid(
                    "party.members[0]",
                    "put the leader first in the cast and start the party with slot 0",
                ));
            }
            if party.members.len() > PARTY_SLOTS {
                return Err(invalid("party.members", format!("a party holds at most {PARTY_SLOTS} members")));
            }
            for (index, &member) in party.members.iter().enumerate() {
                if party.members[..index].contains(&member) {
                    return Err(invalid(
                        format!("party.members[{index}]"),
                        "this member is already in the party",
                    ));
                }
                if member >= self.cast.len() {
                    return Err(invalid(format!("party.members[{index}]"), "there's nobody at that place"));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references_follow_fields_through_compact_and_pretty_ron() {
        let source = include_str!("../../../content/scenarios/ground-trip.scenario.ron");
        let original: ScenarioDocument = sapphire_serialize::from_ron(source).expect("trip");
        let compact = source
            .replace("\n        shelf:", " /* on this line */ shelf:")
            .replace(&original.about, "compare with ground-trip.scenario.ron");
        let edited: ScenarioDocument = sapphire_serialize::from_ron(&compact).expect("compact trip");
        let pretty = sapphire_serialize::to_ron(&edited).expect("written");
        let round_trip: ScenarioDocument = sapphire_serialize::from_ron(&pretty).expect("pretty trip");
        assert_eq!(original.references().filter(|(field, _)| *field == "shelf").count(), 2);
        assert!(original.references().eq(edited.references()));
        assert!(original.references().eq(round_trip.references()));
    }

    /// A field's name, and what spoils it.
    type Spoiled = (&'static str, fn(&mut ScenarioDocument));

    fn arena_fight() -> ScenarioDocument {
        sapphire_serialize::from_ron(include_str!("../../../content/scenarios/arena-fight.scenario.ron"))
            .expect("reads")
    }

    /// Each thing that can be wrong says where, and these are what a document's author has to go on.
    #[test]
    fn a_bad_document_is_refused_naming_the_field() {
        let cases: [Spoiled; 15] = [
            ("max_actors", |d| d.max_actors = 1),
            ("cast[0].at", |d| d.cast[0].at.clear()),
            ("zone", |d| d.zone = Some(String::new())),
            ("timelines[0]", |d| d.timelines = vec![" ".to_owned()]),
            ("flags", |d| d.flags = Some(String::new())),
            ("encounters[1]", |d| d.encounters = vec!["e".to_owned(); 2]),
            ("cleared[1]", |d| d.cleared = vec!["e".to_owned(); 2]),
            ("about", |d| d.about.clear()),
            ("max_actors", |d| d.max_actors = 0),
            ("moves", |d| d.moves.clear()),
            ("cast", |d| d.cast.clear()),
            ("encounters", |d| d.encounters = vec!["x.encounter.ron".to_owned()]),
            ("cast[1].moves", |d| d.cast[1].moves = "dancer".to_owned()),
            ("cast[1].faction", |d| d.cast[1].faction = 17),
            ("cast[0].brain", |d| d.cast[0].brain = true),
        ];
        for (field, spoil) in cases {
            let mut document = arena_fight();
            spoil(&mut document);
            let error = document.check().err().unwrap_or_else(|| panic!("{field} passed"));
            assert!(error.to_string().contains(&format!("`{field}`")), "{field}: {error}");
        }
        let mut document = arena_fight();
        document.party = Some(CastParty { members: vec![0, 0], swap_cooldown: 1, rest: 1 });
        assert_eq!(document.check().unwrap_err().field, "party.members[1]");
        document.party = Some(CastParty { members: vec![0, 1, 2, 3], swap_cooldown: 1, rest: 1 });
        assert_eq!(document.check().unwrap_err().field, "party.members");
        document.party = Some(CastParty { members: vec![0, 9], swap_cooldown: 1, rest: 1 });
        let error = document.check().expect_err("nobody's there");
        assert!(error.to_string().contains("`party.members[1]`"), "{error}");
        document.party = Some(CastParty { members: vec![1, 0], swap_cooldown: 1, rest: 1 });
        let error = document.check().expect_err("the player would be benched");
        assert!(error.to_string().contains("`party.members[0]`"), "{error}");
    }

    #[test]
    fn a_field_nobody_knows_is_refused() {
        let text = r#"(type: "sapphire::gameplay::ScenarioDocument", version: 1, data: (
            about: "a", max_actors: 2, colliders: "c", moves: [], cast: [], tokens: 3,
        ))"#;
        let error = sapphire_serialize::from_ron::<ScenarioDocument>(text).expect_err("no such field");
        assert!(error.to_string().contains("tokens"), "{error}");
    }
}
