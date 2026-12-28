//! One playable kind (M5 C8): `<name>.playable.ron`, cooked to `.splayable`, as a kind of enemy is
//! ([`crate::EnemyDocument`]).
//!
//! ```ron
//! (
//!     type: "sapphire::moves::PlayableDocument",
//!     version: 4,
//!     data: (
//!         // The key of its name in the game's words: what the party's slots on the HUD call it.
//!         name: "character-name-wanderer",
//!         // Its `.moves.ron`, by the ID in its sidecar: the simulation's half.
//!         moves: "c1d2e3f4-...",
//!         look: (
//!             mesh: "...", rig: "...", graph: "...", seed: 1,
//!             held: Some((mesh: "...", joint: "J_Bip_R_Hand", offset: (0.0, 0.0, 0.4), rotation: (0.0, 0.0, 0.0, 1.0))),
//!             expression: Some((preset: "relaxed", weight: 0.35)),
//!             // Its own `.motion.ron`, if it has one (M5 C4): the shared motion document otherwise.
//!             motion: Some("..."),
//!         ),
//!         // Its other looks (M6 C9): costume and skin variant documents (`.variant.ron`) over `look.mesh`.
//!         looks: ["..."],
//!     ),
//! )
//! ```
//!
//! **Two halves, as an enemy's.** [`PlayableDocument::moves`] names the simulation's half, which stays
//! compiled in as every kind's does (m5-plan §3, "The simulation's data"): a scenario names the set its
//! members play and the kind each draws as, and checks that the two agree. The cooked kind holds only the
//! look, which the stage reads by the kind's ID, so nothing cooked here reaches a step or a checksum.
//!
//! **What it points at rather than copies:**
//!
//! - its **springs** are its rig's: the model's own spring chains and colliders (a VRM's
//!   `VRMC_springBone`), cooked into the rig sub-asset [`PlayableLookDocument::rig`] names.
//! - its **motion** (M5 C4): how stiff its springs are, how much of its IK shows, and which of its spring
//!   chains it wears as cloth, a motion document (`sapphire_anim`'s `CharacterMotion`) of its own that
//!   [`PlayableLookDocument::motion`] names. A kind that names none moves by the game's shared one, as every
//!   kind did before. Cloth names the rig's chains, which is why it's the kind's to name, and so does the
//!   wind (M6 Y3). Since Y3 every shipped playable names its own, the heroine `heroine.motion.ron`, so live
//!   tuning's and a game's shared motion reach none of them: tune each in its own document.
//!
//! **Its looks** (M6 C9) are variant documents (`sapphire_assets::variant`): its mesh with other materials,
//! slots hidden or meshes attached, each a costume or a skin a player could wear. The kind names them and the
//! stage reads none: choosing one and drawing it is W19's.
//!
//! **What's checked where.** [`PlayableDocument::check`] holds what the document says by itself: a name, a
//! rig that is its mesh's own sub-asset (a VRM's rig is derived from the model's ID), a weapon's joint and
//! numbers, and no look named twice. A cook holds what it names to the right kinds of asset, each look to a
//! variant of the kind's own mesh, and its expression to a preset the rigs know. That the weapon's joint is
//! one of the mesh's skeleton is the stage's to check when it loads the kind, since only the cooked skeleton
//! says.

use bevy_reflect::{Reflect, TypePath};
use sapphire_reflect::{Decoder, VersionError, Versioned, decode_versioned};
use sapphire_serialize::cooked::{self, AlignedVec};
use sapphire_serialize::{AssetId, CookedError, DocumentError};
use serde::{Deserialize, Serialize};

/// What a cooked playable kind's file name ends with.
pub const PLAYABLE_EXTENSION: &str = "splayable";

/// The sub-asset of a character model that holds its rig, as a cook names it: a kind's rig is its mesh's.
pub const RIG_SUB_ASSET: &str = "rig";

/// The prefix of every playable kind's name: the HUD reads a character's name under it (`hud.ui.ron`).
pub const NAME_PREFIX: &str = "character-name-";

/// A playable kind's document, `.playable.ron`, which compiles to a [`Playable`].
#[derive(Reflect, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[type_path = "sapphire::moves"]
#[serde(deny_unknown_fields)]
pub struct PlayableDocument {
    /// The key of its name in the game's words, a string table's message under [`NAME_PREFIX`]: what the
    /// party's slots call it.
    pub name: String,
    /// Its set of moves: the `.moves.ron`'s ID, which a scenario holding the kind plays. The cooked kind
    /// doesn't hold it: the simulation's half is compiled in, and a cook only checks it's a set of moves.
    pub moves: AssetId,
    pub look: PlayableLookDocument,
    /// Its other looks (M6 C9): variant documents' IDs, each a variant of [`PlayableLookDocument::mesh`], in
    /// the order a wardrobe lists them. None by default.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub looks: Vec<AssetId>,
}

impl Versioned for PlayableDocument {
    /// 1: M5 C8. 2: M5 C4, `look.motion`; a version 1 document reads as it is, with none. 3: M5 Z3,
    /// `look.body_contacts` gone, which nothing read once a fight bound its bodies by its own joints; a
    /// version 1 or 2 document that writes it reads with it dropped. 4: M6 C9, `looks`; a version 3 document
    /// reads as it is, with none.
    const VERSION: u32 = 4;

    fn upgrade<D: Decoder>(version: u32, data: D) -> Result<Self, VersionError<D::Error>> {
        match version {
            1 => decode_versioned::<v1::PlayableDocument, D>(version, data).map(Into::into),
            2 => decode_versioned::<v2::PlayableDocument, D>(version, data).map(Into::into),
            3 => decode_versioned::<v3::PlayableDocument, D>(version, data).map(Into::into),
            _ => Err(VersionError::TooOld { found: version, oldest: 1 }),
        }
    }
}

/// The document as M5 Z3 wrote it, before a kind could name its other looks.
mod v3 {
    use sapphire_reflect::Versioned;
    use sapphire_serialize::AssetId;
    use serde::Deserialize;

    use super::PlayableLookDocument;

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(super) struct PlayableDocument {
        name: String,
        moves: AssetId,
        look: PlayableLookDocument,
    }

    impl Versioned for PlayableDocument {
        const VERSION: u32 = 3;
    }

    impl From<PlayableDocument> for super::PlayableDocument {
        fn from(old: PlayableDocument) -> Self {
            Self { name: old.name, moves: old.moves, look: old.look, looks: Vec::new() }
        }
    }
}

/// The document as M5 C4 wrote it, with the joints a body touched by, which nothing reads.
mod v2 {
    use sapphire_reflect::Versioned;
    use sapphire_serialize::AssetId;
    use serde::Deserialize;

    use super::{HeldWeaponDocument, RestExpression};

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(super) struct PlayableDocument {
        name: String,
        moves: AssetId,
        look: PlayableLookDocument,
    }

    impl Versioned for PlayableDocument {
        const VERSION: u32 = 2;
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct PlayableLookDocument {
        mesh: AssetId,
        rig: AssetId,
        graph: AssetId,
        seed: u32,
        #[serde(default)]
        held: Option<HeldWeaponDocument>,
        #[serde(default)]
        #[expect(dead_code, reason = "read so an older document parses, and dropped")]
        body_contacts: Vec<String>,
        #[serde(default)]
        expression: Option<RestExpression>,
        #[serde(default)]
        motion: Option<AssetId>,
    }

    impl From<PlayableDocument> for super::PlayableDocument {
        fn from(old: PlayableDocument) -> Self {
            let PlayableLookDocument { mesh, rig, graph, seed, held, body_contacts: _, expression, motion } =
                old.look;
            Self {
                name: old.name,
                moves: old.moves,
                look: super::PlayableLookDocument { mesh, rig, graph, seed, held, expression, motion },
                looks: Vec::new(),
            }
        }
    }
}

/// The document as M5 C8 wrote it, before a kind could name a motion document.
mod v1 {
    use sapphire_reflect::Versioned;
    use sapphire_serialize::AssetId;
    use serde::Deserialize;

    use super::{HeldWeaponDocument, RestExpression};

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(super) struct PlayableDocument {
        name: String,
        moves: AssetId,
        look: PlayableLookDocument,
    }

    impl Versioned for PlayableDocument {
        const VERSION: u32 = 1;
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct PlayableLookDocument {
        mesh: AssetId,
        rig: AssetId,
        graph: AssetId,
        seed: u32,
        #[serde(default)]
        held: Option<HeldWeaponDocument>,
        #[serde(default)]
        #[expect(dead_code, reason = "read so an older document parses, and dropped")]
        body_contacts: Vec<String>,
        #[serde(default)]
        expression: Option<RestExpression>,
    }

    impl From<PlayableDocument> for super::PlayableDocument {
        fn from(old: PlayableDocument) -> Self {
            let PlayableLookDocument { mesh, rig, graph, seed, held, body_contacts: _, expression } =
                old.look;
            Self {
                name: old.name,
                moves: old.moves,
                look: super::PlayableLookDocument { mesh, rig, graph, seed, held, expression, motion: None },
                looks: Vec::new(),
            }
        }
    }
}

/// What draws one.
#[derive(Reflect, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlayableLookDocument {
    /// A skinned character model, whose skin names its skeleton.
    pub mesh: AssetId,
    /// Its rig: humanoid bones, constraints, springs and expressions. Always the mesh's own
    /// ([`RIG_SUB_ASSET`]).
    pub rig: AssetId,
    /// Its animation graph: the clips it plays.
    pub graph: AssetId,
    /// What sets its graph's draws (its blinks) apart from another kind's. A golden pins each kind's.
    pub seed: u32,
    /// The weapon it holds that isn't skinned in, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<HeldWeaponDocument>,
    /// The expression its face rests on, if any: a preset its rig knows, by name, and how much of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expression: Option<RestExpression>,
    /// Its own motion document (`<name>.motion.ron`, M5 C4), if it has one: its springs' tuning, its IK's
    /// weights and the chains it wears as cloth. None moves it by the game's shared one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motion: Option<AssetId>,
}

/// A weapon a kind holds, drawn on its own and placed at a joint by a socket.
#[derive(Reflect, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeldWeaponDocument {
    /// Its mesh.
    pub mesh: AssetId,
    /// The joint that holds it, by the skeleton's name.
    pub joint: String,
    /// The socket: its mesh's place in the joint's space, a translation in metres and a rotation as a
    /// quaternion (x, y, z, w). A moves document's paths that follow that joint use the same numbers, so
    /// what's drawn is what the hit volumes sweep.
    pub offset: [f32; 3],
    pub rotation: [f32; 4],
}

/// The expression a face rests on.
#[derive(Reflect, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestExpression {
    /// A VRM preset's name, which its rig binds.
    pub preset: String,
    /// 0 to 1.
    pub weight: f32,
}

/// A playable kind that can't be read or cooked.
#[derive(Debug, thiserror::Error)]
pub enum PlayableError {
    /// Boxed: RON's errors are large.
    #[error(transparent)]
    Document(Box<DocumentError>),
    #[error("`{field}`: {problem}")]
    Invalid { field: String, problem: String },
    #[error(transparent)]
    Cooked(#[from] CookedError),
    /// Cooked data that isn't what any document compiles to.
    #[error("cooked playable kind is damaged: {0}")]
    Damaged(String),
}

fn invalid(field: impl Into<String>, problem: impl Into<String>) -> PlayableError {
    PlayableError::Invalid { field: field.into(), problem: problem.into() }
}

impl PlayableDocument {
    /// Reads a document and checks what it can say by itself.
    pub fn parse(text: &str) -> Result<Self, PlayableError> {
        let document: Self =
            sapphire_serialize::from_ron(text).map_err(|error| PlayableError::Document(Box::new(error)))?;
        document.check()?;
        Ok(document)
    }

    /// Checks everything that needs nothing outside the document, naming the field.
    pub fn check(&self) -> Result<(), PlayableError> {
        self.compile().check()
    }

    /// The kind it compiles to.
    pub fn compile(&self) -> Playable {
        let look = &self.look;
        Playable {
            name: self.name.clone(),
            mesh: look.mesh,
            rig: look.rig,
            graph: look.graph,
            seed: look.seed,
            held: look.held.as_ref().map(|held| HeldWeapon {
                mesh: held.mesh,
                joint: held.joint.clone(),
                offset: held.offset,
                rotation: held.rotation,
            }),
            expression: look
                .expression
                .as_ref()
                .map(|rest| RestPose { preset: rest.preset.clone(), weight: rest.weight }),
            motion: look.motion,
            looks: self.looks.clone(),
        }
    }
}

/// A weapon a kind holds, cooked. See [`HeldWeaponDocument`].
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct HeldWeapon {
    pub mesh: AssetId,
    pub joint: String,
    pub offset: [f32; 3],
    pub rotation: [f32; 4],
}

/// The expression a face rests on, cooked. See [`RestExpression`].
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct RestPose {
    pub preset: String,
    pub weight: f32,
}

/// One playable kind, cooked (`.splayable`): what the stage draws it by. See [`PlayableLookDocument`] for
/// each.
#[derive(Clone, Debug, PartialEq, TypePath, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[type_path = "sapphire::moves"]
pub struct Playable {
    /// Its name's key in the game's words.
    pub name: String,
    pub mesh: AssetId,
    pub rig: AssetId,
    pub graph: AssetId,
    pub seed: u32,
    pub held: Option<HeldWeapon>,
    pub expression: Option<RestPose>,
    pub motion: Option<AssetId>,
    /// Its other looks' variants (M6 C9), each once.
    pub looks: Vec<AssetId>,
}

impl Versioned for Playable {
    /// 1: M5 C8. 2: M5 C4, `motion`. 3: M5 Z3, no `body_contacts`. 4: M6 C9, `looks`.
    const VERSION: u32 = 4;
}

impl Playable {
    /// Writes it: the same bytes for the same kind, every time.
    pub fn to_cooked(&self) -> Result<AlignedVec, PlayableError> {
        Ok(cooked::to_cooked(self)?)
    }

    /// Reads a cooked kind, whose bytes must start 16-byte aligned, and checks what it relies on of itself:
    /// bytes from anywhere are refused as a document would be.
    pub fn from_cooked(bytes: &[u8]) -> Result<Self, PlayableError> {
        let archived = cooked::access::<Self>(bytes)?;
        let kind = rkyv::deserialize::<Self, rkyv::rancor::Error>(archived).map_err(CookedError::from)?;
        kind.check().map_err(|error| PlayableError::Damaged(error.to_string()))?;
        Ok(kind)
    }

    /// The assets it names, which loading it doesn't load but which must ship with it: its mesh, rig and
    /// graph, its weapon's mesh, its motion and its looks.
    pub fn named(&self) -> impl Iterator<Item = AssetId> + '_ {
        [self.mesh, self.rig, self.graph]
            .into_iter()
            .chain(self.held.as_ref().map(|held| held.mesh))
            .chain(self.motion)
            .chain(self.looks.iter().copied())
    }

    /// What it says by itself, naming the document's field.
    fn check(&self) -> Result<(), PlayableError> {
        if self.name.strip_prefix(NAME_PREFIX).is_none_or(str::is_empty) {
            return Err(invalid("name", format!("a playable kind's name's key is `{NAME_PREFIX}<kind>`")));
        }
        if self.rig != self.mesh.sub_asset(RIG_SUB_ASSET) {
            let rig = self.mesh.sub_asset(RIG_SUB_ASSET);
            return Err(invalid("look.rig", format!("{} isn't its mesh's rig, which is {rig}", self.rig)));
        }
        if let Some(held) = &self.held {
            if held.joint.is_empty() {
                return Err(invalid("look.held.joint", "a name is empty"));
            }
            if !held.offset.iter().chain(&held.rotation).all(|value| value.is_finite()) {
                return Err(invalid("look.held", "its socket's numbers aren't all finite"));
            }
            let length = held.rotation.iter().map(|value| value * value).sum::<f32>();
            if !(0.98..=1.02).contains(&length) {
                return Err(invalid("look.held.rotation", "a rotation is a unit quaternion"));
            }
        }
        if let Some(rest) = &self.expression
            && (rest.preset.is_empty() || !(0.0..=1.0).contains(&rest.weight))
        {
            return Err(invalid("look.expression", "a preset's name and a weight from 0 to 1"));
        }
        for (index, id) in self.looks.iter().enumerate() {
            if self.looks[..index].contains(id) {
                return Err(invalid(format!("looks[{index}]"), format!("{id} is named twice")));
            }
        }
        Ok(())
    }
}

impl ArchivedPlayable {
    /// It, out of the archive: what a stage keeps while it draws one. The archive was checked when it was
    /// read ([`Playable::from_cooked`]).
    #[must_use]
    pub fn to_playable(&self) -> Playable {
        rkyv::deserialize::<Playable, rkyv::rancor::Error>(self)
            .expect("a checked kind deserializes: nothing in it can fail")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KIND: &str = include_str!("../test_content/slice.playable.ron");

    fn document() -> PlayableDocument {
        PlayableDocument::parse(KIND).expect("parses")
    }

    #[test]
    fn it_reads_writes_and_cooks_the_same_bytes() {
        let kind = document().compile();
        let cooked = kind.to_cooked().expect("cooks");
        assert_eq!(Playable::from_cooked(&cooked).expect("reads"), kind);
        assert_eq!(cooked.as_slice(), document().compile().to_cooked().unwrap().as_slice());
        let text = sapphire_serialize::to_ron(&document()).expect("writes");
        let again: PlayableDocument = sapphire_serialize::from_ron(&text).expect("reads what it wrote");
        assert_eq!(again, document());
        assert_eq!(kind.named().count(), 4, "mesh, rig, graph and the weapon's mesh");
    }

    /// A version 1 document, from before a kind could name a motion document, reads as it was, naming none;
    /// one of version 2 names its motion, through a write and a cook, and the asset ships with the kind.
    /// Version 1 can't name one.
    #[test]
    fn a_kind_names_its_own_motion_from_version_two() {
        assert!(KIND.contains("version: 1"), "the test kind is of version 1");
        assert_eq!(document().look.motion, None);
        let motion = "0f1e2d3c-4b5a-4968-8776-655443322110";
        let named = KIND.replacen("version: 1", "version: 2", 1).replacen(
            "seed: 3,",
            &format!("seed: 3, motion: Some(\"{motion}\"),"),
            1,
        );
        let document = PlayableDocument::parse(&named).expect("reads");
        assert_eq!(document.look.motion, Some(AssetId::from_text(motion)));
        let text = sapphire_serialize::to_ron(&document).expect("writes");
        assert_eq!(PlayableDocument::parse(&text).expect("reads what it wrote"), document);
        let kind = Playable::from_cooked(&document.compile().to_cooked().unwrap()).expect("cooks");
        assert_eq!(kind.motion, Some(AssetId::from_text(motion)));
        assert!(kind.named().any(|id| id == AssetId::from_text(motion)), "its motion ships with it");
        let old = named.replacen("version: 2", "version: 1", 1);
        let error = PlayableDocument::parse(&old).expect_err("version 1 has no motion").to_string();
        assert!(error.contains("motion"), "{error}");
    }

    #[test]
    fn version_zero_reports_the_first_supported_schema() {
        let old = KIND.replacen("version: 1", "version: 0", 1);
        let error = PlayableDocument::parse(&old).unwrap_err().to_string();
        assert!(error.contains("oldest supported, 1"), "{error}");
    }

    /// The joints a body touched by left the document at version 3 (M5 Z3): a version 1 or 2 document that
    /// writes them reads with them dropped, and one of version 3 that does is refused, as any field nobody
    /// knows is.
    #[test]
    fn body_contacts_are_dropped_before_version_three_and_refused_from_it() {
        let contacts = "seed: 3, body_contacts: [\"hips\", \"foot.l\"],";
        let v1 = KIND.replacen("seed: 3,", contacts, 1);
        assert_ne!(v1, KIND);
        assert_eq!(PlayableDocument::parse(&v1).expect("version 1 reads"), document());
        let v2 = v1.replacen("version: 1", "version: 2", 1);
        assert_eq!(PlayableDocument::parse(&v2).expect("version 2 reads"), document());
        let v3 = v1.replacen("version: 1", "version: 3", 1);
        let error = PlayableDocument::parse(&v3).expect_err("no such field from version 3").to_string();
        assert!(error.contains("body_contacts"), "{error}");
        let text = sapphire_serialize::to_ron(&document()).expect("writes");
        assert!(!text.contains("body_contacts"), "{text}");
    }

    /// A version 3 document, from before a kind could name its other looks, reads with none (as the test kind,
    /// of version 1, does); one of version 4 names them through a write and a cook, and they ship with the kind.
    /// Version 3 can't name one, and no look is named twice.
    #[test]
    fn a_kind_names_its_looks_from_version_four() {
        assert!(document().looks.is_empty());
        let v3 = KIND.replacen("version: 1", "version: 3", 1);
        assert_eq!(PlayableDocument::parse(&v3).expect("version 3 reads").looks, Vec::new());
        let looks = ["0f1e2d3c-4b5a-4968-8776-655443322110", "1a2b3c4d-5e6f-4a7b-8c9d-0e1f2a3b4c5d"];
        let field = format!("looks: [\"{}\", \"{}\"],", looks[0], looks[1]);
        let named =
            v3.replacen("version: 3", "version: 4", 1).replacen("look: (", &format!("{field} look: ("), 1);
        let document = PlayableDocument::parse(&named).expect("reads");
        let ids = looks.map(AssetId::from_text);
        assert_eq!(document.looks, ids);
        let text = sapphire_serialize::to_ron(&document).expect("writes");
        assert_eq!(PlayableDocument::parse(&text).expect("reads what it wrote"), document);
        let kind = Playable::from_cooked(&document.compile().to_cooked().unwrap()).expect("cooks");
        assert_eq!(kind.looks, ids);
        assert!(ids.iter().all(|id| kind.named().any(|named| named == *id)), "its looks ship with it");
        let old = named.replacen("version: 4", "version: 3", 1);
        let error = PlayableDocument::parse(&old).expect_err("version 3 has no looks").to_string();
        assert!(error.contains("looks"), "{error}");
        let mut twice = document;
        twice.looks.push(ids[0]);
        let error = twice.check().expect_err("a look twice").to_string();
        assert!(error.contains("`looks[2]`"), "{error}");
        let text = sapphire_serialize::to_ron(&PlayableDocument::parse(KIND).unwrap()).expect("writes");
        assert!(!text.contains("looks"), "none is written as none: {text}");
    }

    #[test]
    fn a_field_nobody_knows_is_refused() {
        let text = KIND.replacen("seed: 3,", "seed: 3, springs: 2,", 1);
        assert_ne!(text, KIND);
        let error = PlayableDocument::parse(&text).expect_err("no such field").to_string();
        assert!(error.contains("springs"), "{error}");
        let text = KIND.replacen("joint: \"hand.r\",", "joint: \"hand.r\", scale: 2.0,", 1);
        assert_ne!(text, KIND);
        assert!(PlayableDocument::parse(&text).is_err(), "nor in the weapon");
    }

    /// A VRM's rig is its model's sub-asset, so a rig that isn't the mesh's draws one model on another's
    /// bones.
    #[test]
    fn a_rig_that_isnt_the_meshs_is_refused() {
        let mut document = document();
        document.look.rig = AssetId::from_bytes([9; 16]);
        let error = document.check().expect_err("another's rig").to_string();
        assert!(error.contains("`look.rig`"), "{error}");
    }

    /// One bad document per check: the message names the field.
    #[test]
    fn a_bad_document_names_the_field() {
        type Spoil = fn(&mut PlayableDocument);
        let cases: &[(&str, Spoil)] = &[
            ("`name`", |d| d.name = "heroine".to_owned()),
            ("`name`", |d| d.name = NAME_PREFIX.to_owned()),
            ("`look.held.joint`", |d| d.look.held.as_mut().unwrap().joint.clear()),
            ("`look.held`", |d| d.look.held.as_mut().unwrap().offset[1] = f32::NAN),
            ("`look.held.rotation`", |d| d.look.held.as_mut().unwrap().rotation = [0.0; 4]),
            ("`look.expression`", |d| d.look.expression.as_mut().unwrap().weight = 2.0),
        ];
        for (field, spoil) in cases {
            let mut document = document();
            spoil(&mut document);
            let error = document.check().expect_err(field).to_string();
            assert!(error.contains(field), "{field}: {error}");
        }
    }

    #[test]
    fn source_and_cooked_names_must_identify_a_character() {
        for (name, valid) in [(NAME_PREFIX, false), ("other-name", false), ("character-name-slice", true)] {
            let mut source = document();
            source.name = name.to_owned();
            assert_eq!(source.check().is_ok(), valid);
            let bytes = source.compile().to_cooked().unwrap();
            assert_eq!(Playable::from_cooked(&bytes).is_ok(), valid);
        }
    }

    /// Bytes from anywhere: what no document makes is refused.
    #[test]
    fn a_damaged_kind_is_refused() {
        let mut kind = document().compile();
        kind.rig = kind.mesh;
        let cooked = kind.to_cooked().expect("cooks");
        assert!(matches!(Playable::from_cooked(&cooked), Err(PlayableError::Damaged(_))));
    }
}
