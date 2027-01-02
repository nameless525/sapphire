//! The holds there are, by name: the [`HoldBook`], a document.
//!
//! The shipped one is `default_holds.ron`, compiled in. A game has its own in its place, which `holds` names in
//! `content/game.documents.ron`, and a `dev` build takes one that's saved while it runs. Whoever holds somebody then goes
//! on as the old book has it, until they let go.
//!
//! **What isn't here is the asker's:** when a hold begins, how long it lasts and how soon it's offered again. One hold is a
//! greeting of two seconds to a passer-by and lasts as long as a scene wants elsewhere.

use bevy_reflect::TypePath;
use sapphire_body::{AnchorId, EffectorId};
use sapphire_contact::ContactKind;
use sapphire_core::Name;
use sapphire_interaction::{Hold, HoldContact, HoldFault};
use sapphire_reflect::Versioned;
use sapphire_serialize::DocumentError;
use serde::Deserialize;
use thiserror::Error;

/// Right palm to right palm.
pub const HANDSHAKE: Name = Name::new("handshake");
/// Arms round each other: one's round the other's waist, and the other's hands on their shoulders.
pub const EMBRACE: Name = Name::new("embrace");

/// From how far apart two people could reach each other at all, in metres. Whoever greets has to call somebody gone only
/// farther off than that, or they'd be greeted again and again.
const FARTHEST: f32 = 1.5;

/// Every hold somebody may ask a scene for.
#[derive(Clone, Debug, PartialEq, Deserialize, TypePath)]
#[type_path = "sapphire::stage"]
#[serde(try_from = "Written")]
pub struct HoldBook(Vec<Entry>);

impl Versioned for HoldBook {
    /// 1: M7 I6.
    const VERSION: u32 = 1;
}

#[derive(Clone, Debug, PartialEq)]
struct Entry {
    name: Name,
    hold: Hold,
    apart: Option<(f32, f32)>,
}

/// What's wrong with a book.
#[derive(Clone, Debug, PartialEq, Error)]
pub enum HoldBookError {
    #[error("hold {place} has no name", place = .0 + 1)]
    Unnamed(usize),
    #[error("hold {0:?} is in it twice")]
    Twice(String),
    #[error("hold {hold:?}: {fault}")]
    Hold { hold: String, fault: BookFault },
}

/// What's wrong with one hold of it.
#[derive(Clone, Debug, PartialEq, Error)]
pub enum BookFault {
    #[error("two of its people are called {0:?}")]
    SameName(String),
    #[error("nobody in it is called {0:?}")]
    Nobody(String),
    #[error("no body has a place called {0:?}")]
    NoSuchPlace(String),
    #[error("`apart` says how two people stand who greet each other, and it has {0}")]
    NotForTwo(usize),
    #[error("`apart` goes from the least to the most, over 0 and up to {FARTHEST} m")]
    Apart,
    #[error(transparent)]
    Hold(#[from] HoldFault),
}

impl HoldBook {
    /// The shipped holds.
    #[must_use]
    pub fn shipped() -> Self {
        Self::from_ron(include_str!("../../default_holds.ron")).expect("a test reads it")
    }

    pub fn from_ron(text: &str) -> Result<Self, DocumentError> {
        sapphire_serialize::from_ron(text)
    }

    fn entry(&self, name: Name) -> Option<&Entry> {
        self.0.iter().find(|entry| entry.name == name)
    }

    pub(crate) fn find(&self, name: Name) -> Option<&Hold> {
        self.entry(name).map(|entry| &entry.hold)
    }

    /// How far apart two stand who greet each other with the hold of this name, if people do: the least and the most, in
    /// metres between their feet.
    #[must_use]
    pub fn apart(&self, name: Name) -> Option<(f32, f32)> {
        self.entry(name)?.apart
    }

    /// Whether the hold of this name needs the right hand of its `person`, by their place among its people: it takes somebody
    /// or is taken.
    #[must_use]
    pub fn has_right_hand(&self, name: Name, person: usize) -> bool {
        let right = AnchorId::named("palm_r").and_then(EffectorId::standard);
        let contacts = self.find(name).into_iter().flat_map(Hold::contacts);
        let mut ends = contacts.flat_map(|contact| [contact.from, contact.to]);
        ends.any(|(whose, anchor)| whose == person && EffectorId::standard(anchor) == right)
    }
}

/// A book as it's written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Written {
    holds: Vec<WrittenHold>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WrittenHold {
    name: String,
    people: Vec<String>,
    #[serde(default)]
    apart: Option<(f32, f32)>,
    contacts: Vec<WrittenContact>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WrittenContact {
    from: (String, String),
    to: (String, String),
    kind: Kind,
    #[serde(default)]
    facing: bool,
    #[serde(default)]
    slide: f32,
    comes: u16,
    goes: u16,
    required: bool,
}

/// How something is held. Nobody can be told to keep away from somebody yet.
#[derive(Clone, Copy, Deserialize)]
enum Kind {
    Support,
    Grip,
    Touch,
}

impl From<Kind> for ContactKind {
    fn from(kind: Kind) -> Self {
        match kind {
            Kind::Support => Self::Support,
            Kind::Grip => Self::Grip,
            Kind::Touch => Self::Touch,
        }
    }
}

impl TryFrom<Written> for HoldBook {
    type Error = HoldBookError;

    fn try_from(written: Written) -> Result<Self, HoldBookError> {
        let mut entries: Vec<Entry> = Vec::with_capacity(written.holds.len());
        for (place, hold) in written.holds.into_iter().enumerate() {
            if hold.name.is_empty() {
                return Err(HoldBookError::Unnamed(place));
            }
            let name = Name::intern(&hold.name);
            if entries.iter().any(|entry| entry.name == name) {
                return Err(HoldBookError::Twice(hold.name));
            }
            let checked = hold.check().map_err(|fault| HoldBookError::Hold { hold: hold.name, fault })?;
            entries.push(Entry { name, hold: checked, apart: hold.apart });
        }
        Ok(Self(entries))
    }
}

impl WrittenHold {
    fn check(&self) -> Result<Hold, BookFault> {
        let person = |name: &String| self.people.iter().position(|person| person == name);
        if let Some((_, twice)) = self.people.iter().enumerate().find(|(at, name)| person(name) != Some(*at))
        {
            return Err(BookFault::SameName(twice.clone()));
        }
        let end = |(who, place): &(String, String)| {
            let who = person(who).ok_or_else(|| BookFault::Nobody(who.clone()))?;
            let place = AnchorId::named(place).ok_or_else(|| BookFault::NoSuchPlace(place.clone()))?;
            Ok::<_, BookFault>((who, place))
        };
        let contacts = self.contacts.iter().map(|contact| {
            let &WrittenContact { kind, facing, slide, comes, goes, required, .. } = contact;
            let (from, to) = (end(&contact.from)?, end(&contact.to)?);
            Ok(HoldContact { from, to, kind: kind.into(), facing, slide, comes, goes, required })
        });
        let hold = Hold::new(self.people.len(), contacts.collect::<Result<_, BookFault>>()?)?;
        if let Some((least, most)) = self.apart {
            if hold.people() != 2 {
                return Err(BookFault::NotForTwo(hold.people()));
            }
            if !(0.0 < least && least < most && most <= FARTHEST) {
                return Err(BookFault::Apart);
            }
        }
        Ok(hold)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book(holds: &str) -> Result<HoldBook, String> {
        let text = format!("(type: \"sapphire::stage::HoldBook\", version: 1, data: (holds: [{holds}]))");
        HoldBook::from_ron(&text).map_err(|error| error.to_string())
    }

    /// A hold of two by their hands, with something of it written otherwise.
    fn written(from: &str, to: &str) -> String {
        let good = r#"(
            name: "wave", people: ["a", "b"], apart: Some((0.5, 0.85)),
            contacts: [(from: ("a", "palm_r"), to: ("b", "palm_r"), kind: Grip, comes: 9, goes: 9, required: true)],
        )"#;
        assert!(good.contains(from), "{from}");
        good.replacen(from, to, 1)
    }

    #[test]
    fn the_shipped_holds_are_read_as_they_are_written() {
        let book = HoldBook::shipped();
        let palm = AnchorId::named("palm_r").expect("a standard anchor");
        let hands = HoldContact {
            from: (0, palm),
            to: (1, palm),
            kind: ContactKind::Grip,
            facing: true,
            slide: 0.0,
            comes: 18,
            goes: 18,
            required: true,
        };
        assert_eq!(book.find(HANDSHAKE), Some(&Hold::new(2, vec![hands]).expect("a hold")));
        assert_eq!(book.apart(HANDSHAKE), Some((0.5, 0.85)));
        let shoulder = AnchorId::named("shoulder_top_l").expect("a standard anchor");
        let hand = HoldContact { to: (1, shoulder), kind: ContactKind::Touch, ..hands };
        let name = Name::new("hand_on_shoulder");
        assert_eq!(book.find(name), Some(&Hold::new(2, vec![hand]).expect("a hold")));
        assert_eq!(book.apart(name), Some((0.5, 0.65)));
        let embrace = book.find(EMBRACE).expect("it's in it");
        let them = embrace.contacts();
        let goes = |from, to| them.iter().any(|one| (one.from, one.to) == (from, to));
        let place = |who, name| (who, AnchorId::named(name).expect("a standard anchor"));
        assert!(
            goes(place(0, "palm_l"), place(1, "waist_r")) && goes(place(0, "palm_r"), place(1, "waist_l"))
        );
        assert!(goes(place(1, "palm_l"), place(0, "shoulder_top_r")));
        assert!(goes(place(1, "palm_r"), place(0, "shoulder_top_l")));
        assert_eq!((them.len(), book.apart(EMBRACE)), (4, None));
        assert_eq!(book.find(Name::new("a dance")), None);
    }

    /// Whoever lays a hand on a shoulder needs it, and the one with the shoulder doesn't.
    #[test]
    fn a_hold_says_whose_right_hand_it_needs() {
        let book = HoldBook::shipped();
        let needs = |name| [0, 1, 2].map(|person| book.has_right_hand(name, person));
        assert_eq!(needs(HANDSHAKE), [true, true, false]);
        assert_eq!(needs(Name::new("hand_on_shoulder")), [true, false, false]);
        assert_eq!(needs(Name::new("a dance")), [false; 3]);
        let left =
            self::book(&written(r#"("a", "palm_r")"#, r#"("a", "fingertips_l")"#)).expect("a good book");
        assert_eq!([0, 1].map(|person| left.has_right_hand(Name::new("wave"), person)), [false, true]);
    }

    /// Its kinds, and how far off its place it may lie.
    #[test]
    fn a_contact_is_what_it_says() {
        for (written_as, kind) in
            [("Support", ContactKind::Support), ("Grip", ContactKind::Grip), ("Touch", ContactKind::Touch)]
        {
            let one = written("kind: Grip", &format!("kind: {written_as}, slide: 0.05"));
            let book = book(&one).expect("a good book");
            let contact = book.find(Name::new("wave")).expect("it's in it").contacts()[0];
            assert_eq!((contact.kind, contact.slide, contact.facing), (kind, 0.05, false));
        }
        assert!(book(&written("kind: Grip", "kind: KeepOut")).is_err());
    }

    /// Whatever is wrong, the message says in which hold.
    #[test]
    fn the_books_faults_are_named_with_their_hold() {
        let contact =
            r#"(from: ("a", "palm_r"), to: ("b", "chin"), kind: Grip, comes: 9, goes: 9, required: true), "#;
        for (from, to, says) in [
            (r#"("a", "palm_r")"#, r#"("a", "paw_r")"#, r#"no body has a place called "paw_r""#),
            (r#"("a", "palm_r")"#, r#"("c", "palm_r")"#, r#"nobody in it is called "c""#),
            (r#"["a", "b"]"#, r#"["a", "b", "a"]"#, r#"two of its people are called "a""#),
            (r#"["a", "b"]"#, r#"["a", "b", "c"]"#, "`apart` says how two people stand"),
            ("(0.5, 0.85)", "(0.85, 0.5)", "from the least to the most"),
            ("(0.5, 0.85)", "(0.0, 0.85)", "from the least to the most"),
            ("(0.5, 0.85)", "(0.5, 1.6)", "from the least to the most"),
            ("comes: 9", "comes: 301", "over five seconds"),
            ("goes: 9", "goes: 301", "over five seconds"),
            ("required: true", "required: false", "it requires no contact"),
            ("contacts: [", &format!("contacts: [{contact}"), "one hand would hold two things"),
            ("contacts: [", "contacts: [], comes: [", "Unexpected field named `comes`"),
            ("required: true", "required: true, breaks: 3", "Unexpected field named `breaks`"),
        ] {
            let error = book(&written(from, to)).expect_err(to);
            assert!(error.contains(says), "{to}: {error}");
            assert!(says.contains("Unexpected") || error.contains(r#"hold "wave": "#), "{to}: {error}");
        }
        let wave = written("", "");
        assert!(book(&wave).is_ok());
        let twice = book(&format!("{wave}, {wave}")).expect_err("twice");
        assert!(twice.contains(r#"hold "wave" is in it twice"#), "{twice}");
        let unnamed = book(&format!("{wave}, {}", written("wave", ""))).expect_err("no name");
        assert!(unnamed.contains("hold 2 has no name"), "{unnamed}");
    }

    /// Without `apart` it's for whoever asks, and greets nobody.
    #[test]
    fn a_hold_says_whether_it_greets() {
        let apart = |book: HoldBook| {
            assert!(book.find(Name::new("wave")).is_some());
            book.apart(Name::new("wave"))
        };
        assert_eq!(apart(book(&written("", "")).expect("a good book")), Some((0.5, 0.85)));
        assert_eq!(apart(book(&written("apart: Some((0.5, 0.85)),", "")).expect("a good book")), None);
    }
}
