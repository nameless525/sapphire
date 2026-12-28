//! Sets made in place (M6 T12d): a number the text spans as one literal, set to a literal that reads alone as one,
//! leaves the text, the value and the tree's spans a whole read of the new text makes, byte for byte and field for
//! field, on sets drawn at random over a zone (whose rules refuse some) and an assembly (integers, no rules, an
//! untagged enum), with entries reordered, added, removed and undone between them under places held from before;
//! what the zone's rules refuse is refused as a whole read refuses it; a NaN never agrees; any other set reads the
//! whole text; and a gesture's mark takes the text back byte for byte without a copy of it.

use std::sync::Arc;

use bevy_reflect::{FromReflect, GetTypeRegistration, PartialReflect, Reflect, ReflectRef, Typed};
use sapphire_document::spans::{SetSpans, set_spans};
use sapphire_document::walk;
use sapphire_document::{Document, Outcome, PropertyKind, PropertyPath, Refused, Step, kinds, registry_of};
use sapphire_zone::ZoneDocument;
use sapphire_zone::prefab::Assembly;

/// A zone with what a splice must step around: comments by the numbers, some of them not ASCII, a named struct, a
/// placement of several lines, an `Option` written with and without `Some`, a light's colour, a list's last entry
/// with no comma.
const ZONE: &str = r##"// A yard: «庭» — é.
(
    type: "sapphire::zone::ZoneDocument",
    version: 2,
    data: (
        grid: (cell_size: 16.0),
        placements: [
            // A post. 柱
            (id: "post", prefab: "1ff3290e-5fa9-4f61-b891-2ca6d76b285f", at: (-6.0, 0.0, -6.0)),
            (
                id: "turned",
                // A turned one.
                prefab: "1ff3290e-5fa9-4f61-b891-2ca6d76b285f",
                at: (6.0, /* x — ü */ 0.0, -6.0), // where ✓
                turn: 30.0,
            ),
            Placement(id: "named", prefab: "1ff3290e-5fa9-4f61-b891-2ca6d76b285f", at: (0.0, 0.0, 6.0), scale: (1.5, 1.5, 1.5)),
            (id: "rotated", prefab: "1ff3290e-5fa9-4f61-b891-2ca6d76b285f", at: (1.0, 0.0, 1.0), rotation: Some((0.0, 45.0, 0.0)))
        ],
        instances: [(id: "rock", mesh: "f6dcae8b-5937-4299-ba5e-e2f026fc2762", at: (4.0, 0.0, 6.0))],
        lights: [
            (id: "lamp", position: (4.0, 2.5, 6.0), color: (1.0, 0.72, 0.42), intensity: 6.0, range: 8.0),
        ],
    ),
)
"##;

/// An assembly: integers, a schema with no rules of its own, and a scale of an untagged enum, uniform and by axis.
const ASSEMBLY: &str = r##"// A kit tree «木», by its pieces — ñ.
(
    type: "sapphire::pipeline::Assembly",
    version: 1,
    data: (
        kits: {"kenney": "../glb"},
        palette: (columns: 16, /* 列 */ rows: 4, gradient_columns: [1, 3, 5, 7]),
        slots: [(name: "Bark", tile: (1.0, 1.0), projection: Box)],
        surfaces: [(cell: Some((9, /* 行 */ 3)), slot: "Bark")],
        occlusion: (ground: 0.35, ground_height: 2.5, gradient: 0.3),
        place: [
            (piece: "kenney/tree", scale: 3.6), // 一本
            (piece: "kenney/tree", at: (1.0, 0.0, 2.0), turn: 90, scale: (1.0, 2.0, 1.0)),
        ],
    ),
)
"##;

fn open(text: &str) -> Document<ZoneDocument> {
    Document::open(text.to_owned(), kinds::zone(), Arc::new(registry_of::<ZoneDocument>()))
}

fn open_assembly(text: &str) -> Document<Assembly> {
    Document::open(text.to_owned(), kinds::assembly(), Arc::new(registry_of::<Assembly>()))
}

/// A little generator of its own, so a failure names its seed and runs again the same.
struct Draw(u64);

impl Draw {
    fn below(&mut self, count: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) % count as u64) as usize
    }
}

/// Literals a number may be set to: plain, signed, with exponents and underscores, a negative zero, integers, ones
/// the zone's rules refuse (a scale of 0, a light's negative range), a NaN, and ones that don't read as a number of
/// the leaf's type or at all.
const LITERALS: &[&str] = &[
    "0.0",
    "1.0",
    "-1.0",
    "2.5",
    "-0.0",
    "3e2",
    "1.5E-3",
    "12345.678",
    "1_000.5",
    "7",
    "0.1",
    "-6.0",
    "6.0",
    "0",
    "-3",
    "12",
    "255",
    "1_024",
    "4294967296",
    "1e38",
    "inf",
    "NaN",
    "two",
    "1.0.0",
    "0x10",
];

/// Whether `leaf` is a number of one of the types a set in place takes.
fn is_number(leaf: &dyn PartialReflect) -> bool {
    macro_rules! any_of {
        ($($ty:ty),*) => { false $(|| leaf.try_downcast_ref::<$ty>().is_some())* };
    }
    any_of!(f32, f64, u8, u16, u32, u64, usize, i8, i16, i32, i64)
}

/// Every number the text writes, by its path, and its span.
fn written_numbers<T>(document: &Document<T>) -> Vec<(PropertyPath, std::ops::Range<usize>)>
where
    T: Reflect + FromReflect + Typed + GetTypeRegistration + Clone + PartialEq,
{
    let value = document.value().expect("it reads");
    document
        .properties()
        .into_iter()
        .filter(|property| property.kind == PropertyKind::Leaf)
        .filter_map(|property| {
            let leaf = walk::get(value.as_partial_reflect(), &property.path).ok()?;
            is_number(leaf).then_some((property.path, property.written?))
        })
        .collect()
}

fn spliced(text: &str, span: &std::ops::Range<usize>, literal: &str) -> String {
    format!("{}{literal}{}", &text[..span.start], &text[span.end..])
}

/// A document sets are drawn at random over.
struct Walked<T> {
    text: &'static str,
    open: fn(&str) -> Document<T>,
    /// A path every set of reads the whole text: under an untagged enum, which says which variant it is by what it
    /// reads.
    whole_at: fn(&PropertyPath) -> bool,
    /// The list entries are reordered in, added to (by `add`, at a place, a fresh number given) and removed from
    /// between sets.
    list: &'static str,
    add: fn(&mut Document<T>, usize, usize) -> Result<Outcome, Refused>,
}

/// How many sets went in place, how many read the whole text, and how many were given a place gone stale.
fn walk_sets<T>(walked: &Walked<T>, seed: u64, sets: usize) -> (u64, u64, u64)
where
    T: Reflect + FromReflect + Typed + GetTypeRegistration + Clone + PartialEq,
{
    let mut draw = Draw(seed);
    let mut document = (walked.open)(walked.text);
    let list: PropertyPath = walked.list.parse().expect("a path");
    let (mut in_place, mut whole, mut stale) = (0, 0, 0);
    // A path, and its place as it was when it was held: a drag's, which may have gone stale since.
    let mut held: Option<(PropertyPath, PropertyPath)> = None;
    for step in 0..sets {
        // Now and then the list changes under the place held.
        if draw.below(5) == 0 {
            let value = document.value().expect("it reads").as_partial_reflect();
            let ReflectRef::List(items) = walk::get(value, &list).expect("the list").reflect_ref() else {
                panic!("`{list}` is a list")
            };
            let length = items.len();
            let changed = match draw.below(4) {
                0 => document.reorder("reorder", &list, 0, length - 1),
                1 => (walked.add)(&mut document, draw.below(length + 1), step),
                2 if length > 2 => document.remove("remove", &list.join(Step::Index(draw.below(length)))),
                _ => Ok(if document.undo() { Outcome::Changed } else { Outcome::Unchanged }),
            };
            changed.unwrap_or_else(|refused| panic!("seed {seed}, step {step}: {refused}"));
            assert_eq!(document.failure(), None, "seed {seed}, step {step}");
        }
        let numbers = written_numbers(&document);
        let (path, span) = numbers[draw.below(numbers.len())].clone();
        let (path, span, place) = match held.take() {
            // The held path's set, by its place as it was, while its entry is still there.
            Some((was, place)) if draw.below(2) == 0 => match numbers.iter().find(|(at, _)| *at == was) {
                Some((_, span)) => (was, span.clone(), Some(place)),
                None => (path, span, None),
            },
            _ => {
                let now = walk::positional(document.value().expect("reads").as_partial_reflect(), &path)
                    .expect("its place");
                held = Some((path.clone(), now.clone()));
                (path, span, (draw.below(2) == 0).then_some(now))
            }
        };
        let literal = LITERALS[draw.below(LITERALS.len())];
        let before = document.text().to_owned();
        let value = document.value().cloned();
        let expected = spliced(&before, &span, literal);
        let root = document.value().expect("reads").as_partial_reflect();
        let gone = place.as_ref().is_some_and(|place| !walk::placed_as(root, &path, place));
        let (spans, looked) = (set_spans(), walk::key_steps());
        let result = document.set_literal_placed("set", &path, place.as_ref(), literal);
        if gone {
            // A place gone stale is passed over, and the path's keys looked up.
            assert!(walk::key_steps() > looked, "seed {seed}, step {step}: `{path}` by {place:?}");
            stale += 1;
        }
        let SetSpans { in_place: placed, whole: read, .. } = set_spans().since(spans);
        (in_place, whole) = (in_place + placed, whole + read);
        let fresh = (walked.open)(&expected);
        let at = format!("seed {seed}, step {step}: `{path}` (placed {place:?}) to {literal}");
        let alone = !(walked.whole_at)(&path) && literal != "NaN";
        match result {
            Ok(Outcome::Changed) => {
                assert_eq!(document.text(), expected, "{at}");
                assert!(document.value() == fresh.value(), "{at}: its value");
                assert_eq!(document.properties(), fresh.properties(), "{at}: its spans");
                assert_eq!((placed, read), if alone { (1, 0) } else { (0, 1) }, "{at}: in place");
            }
            Ok(Outcome::Unchanged) => assert_eq!(document.text(), before, "{at}"),
            Err(refused) => {
                assert_eq!(document.text(), before, "{at}: a refusal leaves the text");
                assert!(document.value().cloned() == value, "{at}: and the value");
                match refused {
                    // Its rules, as a whole read of the text says them.
                    Refused::Document(why) => {
                        assert_eq!(
                            fresh.failure().map(|failure| failure.message()),
                            Some(why.as_str()),
                            "{at}"
                        );
                    }
                    Refused::WrongType { .. } => {}
                    // A NaN never agrees, nor a set under an untagged enum that a whole read doesn't make.
                    Refused::Disagrees { .. } if !alone => assert_eq!((placed, read), (0, 1), "{at}"),
                    other => panic!("{at}: {other}"),
                }
            }
        }
    }
    // Every step undone byte for byte.
    while document.undo() {}
    assert_eq!(document.text(), walked.text, "seed {seed}");
    (in_place, whole, stale)
}

#[test]
fn a_set_in_place_is_what_a_whole_read_makes() {
    let zone = Walked {
        text: ZONE,
        open,
        whole_at: |_| false,
        list: "placements",
        add: |document, at, fresh| {
            let mut entry = document.value().expect("reads").placements[0].clone();
            entry.id = format!("added{fresh}");
            entry.at[0] = fresh as f32;
            document.insert("add", &"placements".parse().expect("a path"), at, &entry)
        },
    };
    let assembly = Walked {
        text: ASSEMBLY,
        open: open_assembly,
        whole_at: |path| path.to_string().contains("scale"),
        list: "place",
        add: |document, at, fresh| {
            let mut entry = document.value().expect("reads").place[1].clone();
            entry.at[0] = fresh as f32;
            document.insert("add", &"place".parse().expect("a path"), at, &entry)
        },
    };
    let mut stale_places = 0;
    for seed in 0..6_u64 {
        let (in_place, whole, stale) = walk_sets(&zone, seed, 150);
        assert!(in_place > 40, "seed {seed}: the zone's {in_place} in place, {whole} whole");
        stale_places += stale;
        // The assembly's lists have no keys, so a place held is its path and never stale.
        let (in_place, whole, _) = walk_sets(&assembly, seed, 150);
        assert!(in_place > 30 && whole > 0, "seed {seed}: the assembly's {in_place} in place, {whole} whole");
    }
    assert!(stale_places > 0, "a place gone stale between sets");
}

/// A literal that isn't one value alone, or a number the text leaves out, reads the whole text, as before.
#[test]
fn any_other_set_reads_the_whole_text() {
    let mut document = open(ZONE);
    let spans = set_spans();
    for (axis, literal) in ["-5.0 /* moved */", " -4.0", "-3.0 "].into_iter().enumerate() {
        let path: PropertyPath = format!("placements[\"post\"].at[{axis}]").parse().expect("a path");
        document.set_literal("set", &path, literal).expect("lands");
    }
    assert!(document.text().contains("at: (-5.0 /* moved */,  -4.0, -3.0 )"), "{}", document.text());
    assert_eq!(document.value().expect("reads").placements[0].at, [-5.0, -4.0, -3.0]);
    // `turn`, left out of the post, is written by a set of its own.
    let turn: PropertyPath = "placements[\"post\"].turn".parse().expect("a path");
    document.set_literal("turn", &turn, "15.0").expect("lands");
    assert_eq!(document.value().expect("reads").placements[0].turn, 15.0);
    let SetSpans { in_place, whole, .. } = set_spans().since(spans);
    // The field left out goes by `set_text`, which spells it in the file's style and is no literal's set.
    assert_eq!((in_place, whole), (0, 3), "three literals not alone");
}

/// A place a caller found its entry at is where the set goes, and a place whose entry hasn't that key is passed
/// over for the key.
#[test]
fn a_placed_set_looks_nothing_up_and_a_wrong_place_is_passed_over() {
    let mut document = open(ZONE);
    let path: PropertyPath = "placements[\"named\"].at[2]".parse().expect("a path");
    let right: PropertyPath = "placements[2].at[2]".parse().expect("a path");
    let looked = walk::key_steps();
    document.set_literal_placed("set", &path, Some(&right), "9.0").expect("lands");
    assert_eq!(walk::key_steps(), looked, "found by its place");
    assert_eq!(document.value().expect("reads").placements[2].at[2], 9.0);
    let wrong: PropertyPath = "placements[0].at[2]".parse().expect("a path");
    document.set_literal_placed("set", &path, Some(&wrong), "10.0").expect("lands");
    assert!(walk::key_steps() > looked, "the key looked up");
    let value = document.value().expect("reads");
    assert_eq!((value.placements[2].at[2], value.placements[0].at[2]), (10.0, -6.0), "the named entry's");
}

/// A gesture's mark is taken back along the changes logged since it, byte for byte, its records too, and a mark of
/// a gesture that has ended takes nothing back.
#[test]
fn a_mark_takes_the_text_back_without_a_copy() {
    let mut document = open(ZONE);
    let at = |document: &Document<ZoneDocument>| document.value().expect("reads").placements[1].at;
    let path = |axis: usize| -> PropertyPath {
        format!("placements[\"turned\"].at[{axis}]").parse().expect("a path")
    };
    document.begin_gesture("drag");
    document.set_literal("drag", &path(0), "7.0").expect("lands");
    let (marked, text) = (document.mark(), document.text().to_owned());
    document.set_literal("drag", &path(0), "8.25").expect("lands");
    document.set_literal("drag", &path(2), "-1.0 /* a whole read */").expect("lands");
    document.set_text("drag", &path(1), "2.0").expect("lands");
    document.roll_back(marked);
    assert_eq!(document.text(), text, "byte for byte");
    assert_eq!(at(&document), [7.0, 0.0, -6.0]);
    document.end_gesture();
    assert!(document.undo());
    assert_eq!(document.text(), ZONE, "the gesture one step, of what the mark kept");

    document.begin_gesture("drag");
    let marked = document.mark();
    document.end_gesture();
    document.begin_gesture("again");
    document.set_literal("again", &path(0), "3.0").expect("lands");
    document.roll_back(marked);
    assert_eq!(at(&document)[0], 3.0, "another gesture's mark takes nothing back");
}

#[test]
fn an_upgraded_rim_does_not_accept_a_threshold_its_reader_ignores() {
    use sapphire_assets::material::AnimeCharacterMaterial;
    for version in ["1", "0x1", "2"] {
        let source = format!(
            r#"(type:"sapphire::render::AnimeCharacterMaterial", version:{version}, data:(rim:(threshold:0.1)))"#
        );
        let schema = kinds::material();
        let mut document =
            Document::open(source.clone(), schema, Arc::new(registry_of::<AnimeCharacterMaterial>()));
        let before = document.revision();
        let outcome = document.set_literal("threshold", &"rim.threshold".parse().unwrap(), "0.2");
        if version == "2" {
            assert_eq!(outcome, Ok(Outcome::Changed));
        } else {
            assert!(outcome.is_err());
            assert_eq!(document.text(), source);
            assert_eq!(document.revision(), before);
            assert!(document.last_step().is_none());
        }
        assert_eq!(document.value(), (schema.parse)(document.text()).ok().as_ref());
    }
}

#[test]
fn a_discarded_preview_mark_cannot_roll_back_its_replacement() {
    let path = |axis: usize| -> PropertyPath {
        format!("placements[\"turned\"].at[{axis}]").parse().expect("a path")
    };
    let mut doc = open(ZONE);
    doc.begin_gesture("drag");
    let start = doc.mark();
    doc.set_literal("drag", &path(2), "4.0").expect("ancestor");
    let ancestor = doc.mark();
    let original = (doc.text().to_owned(), doc.gesture_step());
    doc.set_literal("drag", &path(0), "2.0").expect("first preview");
    doc.set_literal("drag", &path(1), "1.0").expect("first preview");
    let discarded = doc.mark();
    assert_eq!(discarded.bytes(), 0);
    doc.roll_back(ancestor.clone());
    for (axis, value) in [(0, "5.0"), (1, "3.0"), (0, "7.0")] {
        doc.set_literal("drag", &path(axis), value).expect("new preview");
        let current = (doc.text().to_owned(), doc.revision(), doc.gesture_step(), doc.logged());
        doc.roll_back(discarded.clone());
        assert_eq!((doc.text().to_owned(), doc.revision(), doc.gesture_step(), doc.logged()), current);
    }
    doc.roll_back(ancestor);
    assert_eq!((doc.text().to_owned(), doc.gesture_step()), original);
    doc.roll_back(start);
    assert_eq!(doc.text(), ZONE);
    assert_eq!(doc.gesture_step(), None);
}
