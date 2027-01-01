//! The fuzz the design leans on, over the real documents: every property of every file takes edits, each of
//! which either lands and undoes to the same bytes or is refused with the text as it was, and random runs of
//! edits undo and redo to the same bytes.

#![allow(clippy::print_stdout, reason = "with --nocapture, its numbers are what it is run for")]

mod support;

use bevy_reflect::{FromReflect, GetTypeRegistration, PartialReflect, Reflect, ReflectRef, Typed};
use sapphire_assets::AssetId;
use sapphire_document::document::HISTORY_LIMIT;
use sapphire_document::identity;
use sapphire_document::text::comments;
use sapphire_document::walk::{self, PropertyKind};
use sapphire_document::{
    AnyDocument, Document, DocumentSet, HistoryError, Kind, Noticed, Outcome, Property, PropertyPath,
    Refused, Schema, SetError, Step, Took, WriteRefused, kinds, write,
};
use sapphire_time::Stopwatch;
use support::{Random, Tally, another_value, open, tile, value_of};

/// How many values each property is tried with: enough to go through a float's hard spellings.
const CHOICES_PER_PROPERTY: usize = 8;

/// Whether to try everything: `SAPPHIRE_DOCUMENT_FUZZ=full`, some 22,000 edits and minutes of a debug build.
/// By default each test takes every seventh property (fewer on a long file, [`PROPERTIES_A_FILE`]), so `cargo test`
/// stays quick and still covers each kind.
fn full() -> bool {
    std::env::var_os("SAPPHIRE_DOCUMENT_FUZZ").is_some_and(|value| value == "full")
}

/// The most properties (or lists) one file's walk takes by default, spread evenly over it. An edit reads the whole
/// file again, so a file's walk costs its length times its properties: the weather library's 3,600 properties at
/// every seventh took 20 minutes of Windows' tests on CI (M6 Y8). A file with fewer than seven times this many is
/// walked at every seventh, as before.
const PROPERTIES_A_FILE: usize = 150;

/// The step through a file's `count` properties or lists: every one in a full run, else every seventh, wider on a
/// file too long for [`PROPERTIES_A_FILE`].
fn stride(count: usize) -> usize {
    if full() { 1 } else { count.div_ceil(PROPERTIES_A_FILE).max(7) }
}

/// How many edits a random run makes before undoing them all.
fn run_length() -> usize {
    if full() { 400 } else { 80 }
}

/// Everything that must hold of one edit that landed.
fn hold_to_the_edit<T>(document: &Document<T>, old: &[&str], property: &Property)
where
    T: Reflect + FromReflect + Typed + GetTypeRegistration + Clone + PartialEq,
{
    let path = &property.path;
    let after = document.text();
    let step = document.last_step().expect("a step");
    let record = last_record(document);
    // A leaf or a variant changes inside its own bytes, and nothing around them moves. What's left out of
    // the file goes in with nothing removed.
    match (&property.written, property.kind) {
        (Some(span), PropertyKind::Leaf | PropertyKind::Enum) => {
            let changed = step.change.at..step.change.at + step.change.removed.len();
            assert!(
                span.start <= changed.start && changed.end <= span.end,
                "{path}: {changed:?} isn't inside {span:?}"
            );
        }
        (None, _) => assert_eq!(step.change.removed, "", "{path}: adding it took bytes away"),
        _ => {}
    }
    // A comment goes only with what's replaced around it, and the record says so.
    let new = comments(after);
    assert_eq!(old.len(), new.len() + record.comments_lost, "{path}: lost a comment and didn't say");
    if record.comments_lost == 0 {
        assert_eq!(old, new.as_slice(), "{path}: comments changed");
    }
}

fn last_record<T>(document: &Document<T>) -> &sapphire_document::ChangeRecord
where
    T: Reflect + FromReflect + Typed + GetTypeRegistration + Clone + PartialEq,
{
    document.last_step().expect("a step").records.last().expect("a record")
}

/// Each property, with each of its values, then undone: what the design's whole claim comes to. With `under`, every
/// property whose path starts so, none skipped.
fn every_property<T>(mut document: Document<T>, may_refuse: bool, under: Option<&str>) -> Tally
where
    T: Reflect + FromReflect + Typed + GetTypeRegistration + Clone + PartialEq,
{
    assert_eq!(document.failure(), None, "a real file opens for editing");
    let original = document.text().to_owned();
    let original_comments = comments(&original);
    let mut tally = Tally::default();
    let properties = document.properties();
    assert!(!properties.is_empty());
    let prefix = under.unwrap_or("");
    let properties: Vec<_> =
        properties.iter().filter(|property| property.path.to_string().starts_with(prefix)).collect();
    assert!(!properties.is_empty(), "no property under {prefix}");
    // Under a prefix, every one; over the whole file, #572's stride, so no long file is walked whole.
    let step = if under.is_some() { 1 } else { stride(properties.len()) };
    for property in properties.into_iter().step_by(step) {
        for choice in 0..CHOICES_PER_PROPERTY {
            let value = value_of(&document, property);
            let Some(new) = another_value(value, property.kind, document.registry(), choice) else {
                tally.skipped += 1;
                break;
            };
            let before = held(&document);
            match document.set("fuzz", &property.path, new.as_ref()) {
                Ok(Outcome::Changed) => {
                    tally.edits += 1;
                    if property.written.is_none() {
                        tally.wrote_absent += 1;
                    }
                    hold_to_the_edit(&document, &original_comments, property);
                    let record = last_record(&document);
                    tally.rewrote_whole += usize::from(record.rewrote_whole);
                    assert!(document.is_dirty(), "{}", property.path);
                    assert!(document.undo());
                    assert_eq!(document.text(), original, "{}: undo moved a byte", property.path);
                    assert!(document.redo());
                    assert!(document.undo());
                    assert_eq!(document.text(), original, "{}: redo and undo moved a byte", property.path);
                    assert!(!document.is_dirty());
                }
                Ok(Outcome::Unchanged) => {
                    tally.unchanged += 1;
                    assert_eq!(document.text(), original, "{}: unchanged, but a byte moved", property.path);
                    assert_eq!(held(&document), before, "{}: unchanged, but history moved", property.path);
                }
                Err(Refused::Document(why)) if may_refuse => {
                    tally.refused_by_document += 1;
                    assert_eq!(document.text(), original, "{}: {why}", property.path);
                }
                Err(refused) => panic!("{}: {refused}", property.path),
            }
        }
    }
    tally
}

/// Lists: an entry copied onto each end and into the middle, each entry taken out, each moved. With `under`, every
/// list whose path starts so, none skipped.
fn every_list<T>(mut document: Document<T>, may_refuse: bool, under: Option<&str>) -> Tally
where
    T: Reflect + FromReflect + Typed + GetTypeRegistration + Clone + PartialEq,
{
    let original = document.text().to_owned();
    let mut tally = Tally::default();
    let lists: Vec<_> =
        document.properties().into_iter().filter(|property| property.kind == PropertyKind::List).collect();
    let mut outcome = |document: &mut Document<T>,
                       path: &PropertyPath,
                       before: Held,
                       result: Result<Outcome, Refused>| match result {
        Ok(Outcome::Changed) => {
            tally.edits += 1;
            assert!(document.undo());
            assert_eq!(document.text(), original, "{path}: undo moved a byte");
        }
        Ok(Outcome::Unchanged) => {
            tally.unchanged += 1;
            assert_eq!(document.text(), original, "{path}: unchanged, but a byte moved");
            assert_eq!(held(document), before, "{path}: unchanged, but history moved");
        }
        Err(Refused::Document(why)) if may_refuse => {
            tally.refused_by_document += 1;
            assert_eq!(document.text(), original, "{path}: {why}");
        }
        Err(refused) => panic!("{path}: {refused}"),
    };
    let prefix = under.unwrap_or("");
    let lists: Vec<_> = lists.iter().filter(|list| list.path.to_string().starts_with(prefix)).collect();
    let step = if under.is_some() { 1 } else { stride(lists.len()) };
    for list in lists.into_iter().step_by(step) {
        let length = list_length(value_of(&document, list));
        for at in 0..length {
            let entry = document.entry_path(&list.path, at).expect("an entry");
            let before = held(&document);
            let result = document.remove("fuzz", &entry);
            outcome(&mut document, &entry, before, result);
            let before = held(&document);
            let result = document.reorder("fuzz", &list.path, at, (at + 1) % length);
            outcome(&mut document, &list.path, before, result);
        }
        if length > 0 {
            for at in [0, length / 2, length] {
                let copy = {
                    let value = value_of(&document, list);
                    let ReflectRef::List(items) = value.reflect_ref() else { panic!("a list") };
                    items.get(0).expect("an entry").to_dynamic().expect("clones")
                };
                let before = held(&document);
                let result = document.insert("fuzz", &list.path, at, copy.as_ref());
                outcome(&mut document, &list.path, before, result);
            }
        }
    }
    tally
}

/// What an edit that says it's `Unchanged` must leave as it was beside the text: the steps to undo and redo, and
/// the revision.
type Held = ((usize, usize), u64);

fn held<T>(document: &Document<T>) -> Held
where
    T: Reflect + FromReflect + Typed + GetTypeRegistration + Clone + PartialEq,
{
    (document.history(), document.revision())
}

fn list_length(value: &dyn PartialReflect) -> usize {
    match walk::through(value).reflect_ref() {
        ReflectRef::List(items) => items.len(),
        _ => panic!("a list"),
    }
}

/// A run of edits on top of each other, then all of it undone, redone and undone again.
fn a_random_run<T>(mut document: Document<T>, seed: u64, may_refuse: bool) -> Tally
where
    T: Reflect + FromReflect + Typed + GetTypeRegistration + Clone + PartialEq,
{
    let original = document.text().to_owned();
    let mut random = Random(seed);
    let mut tally = Tally::default();
    let mut texts = Vec::with_capacity(run_length());
    for _ in 0..run_length() {
        let properties = document.properties();
        let property = &properties[random.below(properties.len())];
        let before = document.text().to_owned();
        let history = held(&document);
        let result = match property.kind {
            PropertyKind::List => {
                let length = list_length(value_of(&document, property));
                match (length, random.below(3)) {
                    (0, _) => continue,
                    (_, 0) => {
                        let entry =
                            document.entry_path(&property.path, random.below(length)).expect("an entry");
                        document.remove("fuzz", &entry)
                    }
                    (_, 1) => {
                        document.reorder("fuzz", &property.path, random.below(length), random.below(length))
                    }
                    _ => {
                        let copy = {
                            let ReflectRef::List(items) = value_of(&document, property).reflect_ref() else {
                                panic!("a list")
                            };
                            items.get(random.below(length)).expect("an entry").to_dynamic().expect("clones")
                        };
                        document.insert("fuzz", &property.path, random.below(length + 1), copy.as_ref())
                    }
                }
            }
            kind => {
                let value = value_of(&document, property);
                let Some(new) = another_value(value, kind, document.registry(), random.below(16)) else {
                    continue;
                };
                document.set("fuzz", &property.path, new.as_ref())
            }
        };
        match result {
            Ok(Outcome::Changed) => {
                tally.edits += 1;
                texts.push(before);
            }
            Ok(Outcome::Unchanged) => {
                tally.unchanged += 1;
                assert_eq!(document.text(), before, "{}: unchanged, but a byte moved", property.path);
                assert_eq!(held(&document), history, "{}: unchanged, but history moved", property.path);
            }
            Err(Refused::Document(why)) if may_refuse || is_a_duplicate(&why) => {
                tally.refused_by_document += 1;
                assert_eq!(document.text(), before, "{why}");
            }
            Err(refused) => panic!("{}: {refused}", property.path),
        }
    }
    let last = document.text().to_owned();
    for before in texts.iter().rev() {
        assert!(document.undo());
        assert_eq!(document.text(), before, "an undo in a run moved a byte");
    }
    assert_eq!(document.text(), original);
    while document.redo() {}
    assert_eq!(document.text(), last, "redo got somewhere else");
    while document.undo() {}
    assert_eq!(document.text(), original);
    tally
}

/// A document's parser may reject two fields of one name, though nothing here writes them.
fn is_a_duplicate(why: &str) -> bool {
    why.contains("duplicate")
}

fn run<T>(name: &str, relative: &str, schema: Schema<T>, may_refuse: bool)
where
    T: Reflect + FromReflect + Typed + GetTypeRegistration + Clone + PartialEq,
{
    run_at_least(name, relative, schema, may_refuse, 200);
}

/// The fuzz over one file, held to land more than `least` edits.
fn run_at_least<T>(name: &str, relative: &str, schema: Schema<T>, may_refuse: bool, least: usize)
where
    T: Reflect + FromReflect + Typed + GetTypeRegistration + Clone + PartialEq,
{
    assert!(fuzz(name, relative, schema, may_refuse) > least, "{name}: the fuzz did too little");
}

/// The fuzz over one file, and how many edits landed.
fn fuzz<T>(name: &str, relative: &str, schema: Schema<T>, may_refuse: bool) -> usize
where
    T: Reflect + FromReflect + Typed + GetTypeRegistration + Clone + PartialEq,
{
    let clock = Stopwatch::start();
    let each = every_property(open(relative, schema), may_refuse, None);
    let lists = every_list(open(relative, schema), may_refuse, None);
    let mut random = Tally::default();
    for seed in 1..=3 {
        let run = a_random_run(open(relative, schema), seed, may_refuse);
        random.edits += run.edits;
        random.refused_by_document += run.refused_by_document;
    }
    println!(
        "{name}: {} property edits ({} of what the file leaves out, {} rewrote a whole value, {} refused by the \
         document, {} unchanged, {} properties with nothing to try), {} list edits ({} refused), {} in random \
         runs ({} refused), {:.1} s",
        each.edits,
        each.wrote_absent,
        each.rewrote_whole,
        each.refused_by_document,
        each.unchanged,
        each.skipped,
        lists.edits,
        lists.refused_by_document,
        random.edits,
        random.refused_by_document,
        clock.elapsed().as_secs_f64(),
    );
    each.edits + lists.edits + random.edits
}

#[test]
fn every_property_of_the_players_moves_undoes_to_the_same_bytes() {
    run("player.moves.ron", "content/combat/player/player.moves.ron", kinds::moves(), false);
}

#[test]
fn every_property_of_the_warriors_moves_undoes_to_the_same_bytes() {
    run("warrior.moves.ron", "content/combat/enemy/warrior.moves.ron", kinds::moves(), false);
}

#[test]
fn every_property_of_the_characters_graph_undoes_to_the_same_bytes() {
    run(
        "character.animgraph.ron",
        "content/lookdev/character/character.animgraph.ron",
        kinds::graph(),
        false,
    );
}

#[test]
fn every_property_of_a_cue_undoes_to_the_same_bytes() {
    run("hit_heavy.cue.ron", "content/audio/hit_heavy.cue.ron", kinds::cue(), false);
}

/// No shipped cue has curves yet (M6 U4b), so the fuzz also runs on the audio tests' rain bed, which has one of each
/// target and a looped blend.
#[test]
fn every_property_of_a_cue_with_curves_undoes_to_the_same_bytes() {
    run("rain_bed.cue.ron", "crates/sapphire_audio/testdata/rain_bed.cue.ron", kinds::cue(), false);
}

#[test]
fn every_property_of_a_timeline_undoes_to_the_same_bytes() {
    run(
        "cutscene.timeline.ron",
        "crates/sapphire_timeline/test_content/cutscene.timeline.ron",
        kinds::timeline(),
        false,
    );
    // M7 Q1's lane of holds.
    run(
        "holds.timeline.ron",
        "crates/sapphire_timeline/test_content/holds.timeline.ron",
        kinds::timeline(),
        false,
    );
}

#[test]
fn every_property_of_a_screen_undoes_to_the_same_bytes() {
    run("pause.ui.ron", "content/ui/pause.ui.ron", kinds::ui(), false);
    run("settings.ui.ron", "content/ui/settings.ui.ron", kinds::ui(), false);
    run("character.ui.ron", "content/ui/character.ui.ron", kinds::ui(), false);
}

/// A zone checks everything as it reads, so a value it can't take is refused with the text as it was.
#[test]
fn every_property_of_a_zone_undoes_or_is_refused() {
    run(
        "proving_ground.zone.ron",
        "content/zones/proving_ground/proving_ground.zone.ron",
        kinds::zone(),
        true,
    );
}

/// No shipped zone marks an instance `floats` yet (M6 H5), so the fuzz walks the zone crate's test pond's
/// instances, two of which float: each of their properties, `floats`' size and tether among them, at every stride,
/// lands and undoes to the same bytes or is refused (a size or tether out of its range) with the text as it was.
#[test]
fn every_floater_of_a_zone_undoes_or_is_refused() {
    let path = "crates/sapphire_zone/testdata/floating.zone.ron";
    let each = every_property(open(path, kinds::zone()), true, Some("instances"));
    assert!(
        each.edits >= 6,
        "each instance's properties, the floaters' size and tether among them: {}",
        each.edits
    );
    // A small file: some 160 edits land on the whole of it.
    run_at_least("floating.zone.ron", path, kinds::zone(), true, 100);
}

/// No shipped zone names foliage yet (M6 G1a), so the fuzz runs on the placement tests' grove. Its checks run beside
/// its reading, so no edit is refused.
#[test]
fn every_property_of_a_foliage_document_undoes_to_the_same_bytes() {
    run("grove.foliage.ron", "crates/sapphire_zone/testdata/grove.foliage.ron", kinds::foliage(), false);
}

/// No shipped zone has layers yet (M6 T8b), so the fuzz runs on the zone crate's test layer, the Lantern Ward's Gate
/// Square. A layer checks its entries as it reads, as a zone does, so a value it can't take is refused.
#[test]
fn every_property_of_a_zone_layer_undoes_or_is_refused() {
    run(
        "gate_square.zonelayer.ron",
        "crates/sapphire_zone/testdata/gate_square.zonelayer.ron",
        kinds::zone_layer(),
        true,
    );
}

/// A foliage document's `strokes` (M6 G7), on a grove of its own with two: every leaf of each entry (its cell, its
/// tile) set, and each entry removed, moved and copied, undoes to the same bytes, at every stride. A copy names a
/// cell and a tile twice: the parse lands it, and the document's checks show it as an issue.
#[test]
fn every_stroke_entry_of_a_foliage_document_undoes_to_the_same_bytes() {
    let path = "crates/sapphire_zone/testdata/stroked_grove.foliage.ron";
    let each = every_property(open(path, kinds::foliage()), false, Some("strokes"));
    assert!(each.edits >= 6, "each entry's cell and tile set: {}", each.edits);
    let lists = every_list(open(path, kinds::foliage()), false, Some("strokes"));
    // Two taken out, two moved and three copied, each landed and undone.
    assert!(lists.edits >= 7, "every list edit of the entries: {}", lists.edits);
    run("stroked_grove.foliage.ron", path, kinds::foliage(), true);
}

/// A foliage document's `walls` (M6 G10), on a grove of its own with two strokes: every leaf of each stroke and of
/// each of its vines set, and each stroke and vine removed, moved and copied, undoes to the same bytes, at every
/// stride. A copied stroke names itself twice: the parse lands it, and the document's checks show it as an issue.
#[test]
fn every_wall_stroke_of_a_foliage_document_undoes_to_the_same_bytes() {
    let path = "crates/sapphire_zone/testdata/walled_grove.foliage.ron";
    let each = every_property(open(path, kinds::foliage()), false, Some("walls"));
    assert!(
        each.edits >= 16,
        "each stroke's name and kind and each vine's point and yaw set: {}",
        each.edits
    );
    let lists = every_list(open(path, kinds::foliage()), false, Some("walls"));
    assert!(lists.edits >= 7, "every list edit of the strokes and their vines: {}", lists.edits);
    run("walled_grove.foliage.ron", path, kinds::foliage(), true);
}

/// No shipped zone stands on terrain yet (M6 W12a), so the fuzz runs on the editor's test hills. A terrain document
/// checks its cells and tiles as it reads, so an edit that leaves a cell without a tile is refused. It is a few
/// numbers and a tile a cell, and most edits to a cell are refused, so it is held to 50 edits rather than 200: about 70
/// land on the four by four cells (24 properties, 16 list edits, 29 in the random runs; about 260 refused).
#[test]
fn every_property_of_a_terrain_document_undoes_or_is_refused() {
    run_at_least(
        "hills.terrain.ron",
        "crates/sapphire_zone/testdata/hills.terrain.ron",
        kinds::terrain(),
        true,
        50,
    );
}

/// A ground a particle lands on, walked whole: its `fade` is left out of the file at 0, so `-0.0`, which the
/// fuzz offers every float, writes as it was. The stride over the whole library walked past it until M6 W27's
/// fields moved it, and then it landed as an edit that changed no byte.
#[test]
fn every_property_of_an_effects_ground_undoes_or_is_refused() {
    let path = "crates/sapphire_vfx/default_effects.ron";
    let under = r#"effects["swim_splash_enter"].emitters["drops"].collide"#;
    let each = every_property(open(path, kinds::effects()), true, Some(under));
    assert!(each.edits >= 4, "the ground's bounce, friction, dies and fade: {}", each.edits);
}

/// The library checks everything as it reads, so many values are refused here, each with the text as it
/// was, and that's its rule at work.
#[test]
fn every_property_of_the_default_effects_undoes_or_is_refused() {
    run("default_effects.ron", "crates/sapphire_vfx/default_effects.ron", kinds::effects(), true);
}

/// Every shipped document of `kind`: each in the content and the benchmark's, and those compiled in beside a
/// crate (`extra`).
fn shipped(kind: Kind, extra: &[&str]) -> Vec<String> {
    let mut found: Vec<String> = documents_under_committed()
        .into_iter()
        .filter(|(_, of)| *of == kind)
        .map(|(relative, _)| relative)
        .chain(extra.iter().map(|&relative| relative.to_owned()))
        .collect();
    found.sort();
    assert!(!found.is_empty(), "{kind:?}: none shipped");
    found
}

/// Each shipped document of a kind T4 added, fuzzed whole: every property edit undoes to its bytes, and each
/// edit the kind's reading refuses leaves the text as it was. A small file has little to edit, so the kind's
/// files are held to the fuzz's floor together.
///
/// A document whose values equal one already walked fuzzes as that one did, so it is walked once: the benchmark
/// keeps copies of shipped documents beside its zones (its weather library, its days) under a header of their own,
/// and two of Wren's ramps have the values of ramps walked before them.
fn every_shipped<T>(kind: Kind, extra: &[&str], schema: Schema<T>, may_refuse: bool)
where
    T: Reflect + FromReflect + Typed + GetTypeRegistration + Clone + PartialEq,
{
    let mut walked: Vec<T> = Vec::new();
    let mut edits = 0;
    let mut documents = shipped(kind, extra);
    // What ships first, so it's a benchmark's copy that's left.
    documents.sort_by_key(|relative| relative.starts_with("bench/"));
    for relative in documents {
        let value = open(&relative, schema).value().cloned();
        if value.as_ref().is_some_and(|value| walked.contains(value)) {
            println!("{relative}: the values of a document walked already");
            continue;
        }
        edits += fuzz(&relative, &relative, schema, may_refuse);
        walked.extend(value);
    }
    assert!(edits > 200, "{kind:?}: the fuzz did too little");
}

#[test]
fn every_property_of_every_character_material_undoes_to_the_same_bytes() {
    every_shipped(Kind::Material, &[], kinds::material(), false);
}

#[test]
fn every_property_of_every_environment_material_undoes_to_the_same_bytes() {
    every_shipped(Kind::EnvironmentMaterial, &[], kinds::environment_material(), false);
}

#[test]
fn every_property_of_every_water_material_undoes_to_the_same_bytes() {
    every_shipped(Kind::WaterMaterial, &[], kinds::water_material(), false);
}

#[test]
fn every_property_of_every_ramp_undoes_to_the_same_bytes() {
    every_shipped(Kind::Ramp, &[], kinds::ramp(), false);
}

#[test]
fn every_property_of_every_prefab_undoes_to_the_same_bytes() {
    every_shipped(Kind::Assembly, &[], kinds::assembly(), false);
}

#[test]
fn every_property_of_every_encounter_undoes_to_the_same_bytes() {
    every_shipped(Kind::Encounter, &[], kinds::encounter(), false);
}

#[test]
fn every_property_of_every_dialogue_undoes_to_the_same_bytes() {
    every_shipped(Kind::Dialogue, &[], kinds::dialogue(), false);
}

/// A day checks everything as it reads, so a value it can't take is refused with the text as it was.
#[test]
fn every_property_of_every_day_undoes_or_is_refused() {
    every_shipped(Kind::Day, &["crates/sapphire_world/default_day.ron"], kinds::day(), true);
}

/// A library of light rigs checks everything as it reads, likewise.
#[test]
fn every_property_of_every_light_rig_library_undoes_or_is_refused() {
    every_shipped(
        Kind::LightRigs,
        &["crates/sapphire_world/default_light_rigs.ron"],
        kinds::light_rigs(),
        true,
    );
}

/// The cue table checks everything as it reads (M6 T19), likewise.
#[test]
fn every_property_of_every_cue_table_undoes_or_is_refused() {
    every_shipped(Kind::CueTable, &["crates/sapphire_cues/default_cues.ron"], kinds::cue_table(), true);
}

/// A weather library checks everything as it reads (M6 Y8), each refusal naming its field, likewise: every field of the
/// shipped presets is settable, and one out of range is refused with the text as it was.
#[test]
fn every_property_of_every_weather_library_undoes_or_is_refused() {
    every_shipped(Kind::Weather, &[], kinds::weather(), true);
}

/// A scenario, which T21 made a kind so a script can make the one a made zone's replay runs from.
#[test]
fn every_property_of_every_scenario_undoes_to_the_same_bytes() {
    every_shipped(Kind::Scenario, &[], kinds::scenario(), false);
}

/// A zone's probe grid, which T21b made a kind so a script can make the grid a made zone names.
#[test]
fn every_property_of_every_probe_grid_undoes_to_the_same_bytes() {
    every_shipped(Kind::ProbeGrid, &[], kinds::probe_grid(), false);
}

/// A zone's colliders, which T2 made a kind so a placement moves with what it names.
#[test]
fn every_property_of_every_colliders_document_undoes_to_the_same_bytes() {
    every_shipped(Kind::Colliders, &[], kinds::colliders(), false);
}

/// A path goes through its text and back.
#[test]
fn every_path_prints_and_parses_back() {
    let document = open("content/combat/player/player.moves.ron", kinds::moves());
    for property in document.properties() {
        let printed = property.path.to_string();
        assert_eq!(printed.parse::<PropertyPath>().expect(&printed), property.path);
    }
    let steps: Vec<_> = document.properties().into_iter().flat_map(|p| p.path.steps().to_vec()).collect();
    assert!(steps.iter().any(|step| matches!(step, Step::Key(_))));
    assert!(steps.iter().any(|step| matches!(step, Step::Some)));
}

/// Where the documents a person edits are committed: the content, and the benchmark's documents (`bench/`), which
/// its generator reads and T12 opens in the editor.
const COMMITTED: [&str; 2] = ["content", "bench"];

/// Every file under [`COMMITTED`] a kind knows, by its path from the repository's root, in no order. It walks
/// the folders rather than asking git which files are tracked, so the tests read files and not a repository,
/// and run the same from a source archive: nothing under them is untracked or ignored in a checkout (what's
/// cooked from them goes elsewhere), and a document added but not yet committed is one more to hold to the walker.
fn documents_under_committed() -> Vec<(String, Kind)> {
    let mut found = Vec::new();
    let mut stack: Vec<_> = COMMITTED.iter().map(|folder| support::repository_root().join(folder)).collect();
    while let Some(folder) = stack.pop() {
        for entry in std::fs::read_dir(folder).expect("a folder") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let Some(kind) = Kind::of(&path) else { continue };
            let relative = path.strip_prefix(support::repository_root()).expect("inside");
            found.push((relative.to_string_lossy().into_owned(), kind));
        }
    }
    found
}

/// The walker agrees with every committed document of each kind, the benchmark's too, not just the one a kind's
/// fuzz runs on: a file it disagrees with opens read only, which nothing else would notice.
#[test]
fn every_committed_document_opens_for_editing() {
    let (mut seen, mut count, mut benchmark) = (std::collections::BTreeSet::new(), 0, 0);
    for (relative, kind) in documents_under_committed() {
        benchmark += usize::from(relative.starts_with("bench"));
        let failure = match kind {
            Kind::Moves => open(&relative, kinds::moves()).failure().cloned(),
            Kind::Graph => open(&relative, kinds::graph()).failure().cloned(),
            Kind::Cue => open(&relative, kinds::cue()).failure().cloned(),
            Kind::Effects => open(&relative, kinds::effects()).failure().cloned(),
            Kind::Timeline => open(&relative, kinds::timeline()).failure().cloned(),
            Kind::Ui => open(&relative, kinds::ui()).failure().cloned(),
            Kind::Zone => open(&relative, kinds::zone()).failure().cloned(),
            Kind::ZoneLayer => open(&relative, kinds::zone_layer()).failure().cloned(),
            Kind::Material => open(&relative, kinds::material()).failure().cloned(),
            Kind::EnvironmentMaterial => open(&relative, kinds::environment_material()).failure().cloned(),
            Kind::WaterMaterial => open(&relative, kinds::water_material()).failure().cloned(),
            Kind::Ramp => open(&relative, kinds::ramp()).failure().cloned(),
            Kind::Assembly => open(&relative, kinds::assembly()).failure().cloned(),
            Kind::Encounter => open(&relative, kinds::encounter()).failure().cloned(),
            Kind::Dialogue => open(&relative, kinds::dialogue()).failure().cloned(),
            Kind::Day => open(&relative, kinds::day()).failure().cloned(),
            Kind::LightRigs => open(&relative, kinds::light_rigs()).failure().cloned(),
            Kind::Colliders => open(&relative, kinds::colliders()).failure().cloned(),
            Kind::Foliage => open(&relative, kinds::foliage()).failure().cloned(),
            Kind::CueTable => open(&relative, kinds::cue_table()).failure().cloned(),
            Kind::Terrain => open(&relative, kinds::terrain()).failure().cloned(),
            Kind::Weather => open(&relative, kinds::weather()).failure().cloned(),
            Kind::Scenario => open(&relative, kinds::scenario()).failure().cloned(),
            Kind::ProbeGrid => open(&relative, kinds::probe_grid()).failure().cloned(),
        };
        assert_eq!(failure, None, "{relative}");
        seen.insert(kind);
        count += 1;
    }
    let missing: Vec<_> = Kind::ALL.into_iter().filter(|kind| !seen.contains(kind)).collect();
    assert_eq!(
        missing,
        [Kind::Effects, Kind::ZoneLayer, Kind::Foliage, Kind::CueTable, Kind::Terrain],
        "every kind but effects, zone layers, foliage, cue tables and terrain, which the content has none of (no \
         shipped zone has layers yet, M6 T8b, grows plants, M6 G1a, or stands on terrain, M6 W12a; the cue table is \
         compiled in, M6 T19)"
    );
    assert!(count >= 230, "{count}");
    // The district's ten prefabs, and the district's and the nature zone's days.
    assert!(benchmark >= 12, "{benchmark}");
}

/// A day, a library of light rigs, a weather library and a scenario (M6 T21) have no cook's sidecar, so the editor's
/// first open of one would write a sidecar saying only which document it is: each committed one has it committed,
/// as the effects library's is.
/// The benchmark's documents are left out: its generator names its sources by IDs of its own (`bench::asset_id`).
#[test]
fn every_committed_day_and_light_rig_library_has_its_sidecar() {
    let extras = ["crates/sapphire_world/default_day.ron", "crates/sapphire_world/default_light_rigs.ron"];
    let documents: Vec<String> = documents_under_committed()
        .into_iter()
        .filter(|(relative, kind)| {
            matches!(kind, Kind::Day | Kind::LightRigs | Kind::Weather | Kind::Scenario)
                && relative.starts_with("content")
        })
        .map(|(relative, _)| relative)
        .chain(extras.map(str::to_owned))
        .collect();
    assert!(documents.len() >= 10, "{documents:?}");
    for relative in documents {
        let sidecar = identity::sidecar_path(&support::repository_root().join(&relative));
        let text = std::fs::read_to_string(&sidecar).unwrap_or_else(|error| panic!("{relative}: {error}"));
        assert!(text.contains(identity::DOCUMENT_TYPE), "{relative}: a document's sidecar, with no importer");
        identity::read_id(&sidecar).unwrap_or_else(|error| panic!("{relative}: {error}"));
    }
}

/// Every field a cook's refusal can name of a material (its texture slots' fields, M6 T5) is a path the walker
/// parses, and finds in a shipped document that has it: what Properties marks, and a click will select (T6).
#[test]
fn every_field_a_cook_refusal_names_is_a_path_the_walker_finds() {
    use sapphire_assets::material::MaterialDocument;
    fn look<T>(
        document: &Document<T>,
        named: &mut std::collections::BTreeSet<&'static str>,
        found: &mut std::collections::BTreeSet<&'static str>,
    ) where
        T: MaterialDocument + Reflect + FromReflect + Typed + GetTypeRegistration + Clone + PartialEq,
    {
        let value = document.value().expect("a document that reads");
        for field in value.texture_fields() {
            let path: PropertyPath = field.parse().unwrap_or_else(|error| panic!("{field}: {error}"));
            named.insert(field);
            if walk::get(value.as_partial_reflect(), &path).is_ok() {
                found.insert(field);
            }
        }
    }
    let (mut named, mut found) = (std::collections::BTreeSet::new(), std::collections::BTreeSet::new());
    for (relative, kind) in documents_under_committed() {
        match kind {
            Kind::Material => look(&open(&relative, kinds::material()), &mut named, &mut found),
            Kind::EnvironmentMaterial => {
                look(&open(&relative, kinds::environment_material()), &mut named, &mut found);
            }
            Kind::WaterMaterial => look(&open(&relative, kinds::water_material()), &mut named, &mut found),
            _ => {}
        }
    }
    let missing: Vec<_> = named.difference(&found).collect();
    assert!(missing.is_empty(), "named but found in no document: {missing:?}");
    assert!(found.len() >= 12, "{found:?}");
}

/// A material's kind is its envelope's family, and a family with no kind here is no kind.
#[test]
fn a_materials_kind_is_the_family_its_envelope_names() {
    let mut families = std::collections::BTreeMap::new();
    for (relative, kind) in documents_under_committed() {
        if relative.ends_with(".material.ron") {
            *families.entry(kind).or_insert(0) += 1;
        }
    }
    assert!(families[&Kind::Material] >= 50 && families[&Kind::EnvironmentMaterial] >= 30, "{families:?}");
    // The water garden's brook and pond (M6 H7).
    assert!(families[&Kind::WaterMaterial] >= 2, "{families:?}");
    assert_eq!(families.len(), 3, "{families:?}");
    let sky = support::read("content/samples/sky.material.ron");
    assert_eq!(Kind::of_material(&sky), None, "a sky's material has no kind yet");
    assert_eq!(Kind::of(std::path::Path::new("nowhere/missing.material.ron")), None);
}

/// What one edit costs, for a person dragging: it prints, and asserts nothing, since this Mac's load moves it.
#[test]
fn what_an_edit_costs() {
    let mut document = open("content/combat/player/player.moves.ron", kinds::moves());
    let path: PropertyPath = "moves[0].startup".parse().expect("a path");
    let original = document.text().to_owned();
    let clock = Stopwatch::start();
    const EDITS: u32 = 200;
    for tick in 0..EDITS {
        let value = (tick % 40 + 1).to_string();
        assert_eq!(document.set_text("edit", &path, &value), Ok(Outcome::Changed));
    }
    let edit = clock.elapsed().as_secs_f64() / f64::from(EDITS);
    let clock = Stopwatch::start();
    let mut undone = 0;
    while document.undo() {
        undone += 1;
    }
    let undo = clock.elapsed().as_secs_f64() / f64::from(undone);
    assert_eq!(undone, EDITS);
    assert_eq!(document.text(), original);
    println!(
        "player.moves.ron, {} bytes: {:.2} ms an edit, {:.2} ms an undo",
        document.text().len(),
        edit * 1000.0,
        undo * 1000.0
    );
}

/// A copy of each list's first entry written new, as a value: it comes out spelling no field its type reads
/// the same without, in all five documents. A list of `None`s or a required `None` would stay, and none does.
fn entries_written_new<T>(mut document: Document<T>, may_refuse: bool)
where
    T: Reflect + FromReflect + Typed + GetTypeRegistration + Clone + PartialEq,
{
    let lists: Vec<_> =
        document.properties().into_iter().filter(|property| property.kind == PropertyKind::List).collect();
    let mut wrote = 0;
    for list in &lists {
        let length = list_length(value_of(&document, list));
        if length == 0 {
            continue;
        }
        let copy = {
            let value = value_of(&document, list);
            let ReflectRef::List(items) = value.reflect_ref() else { panic!("a list") };
            items.get(0).expect("an entry").to_dynamic().expect("clones")
        };
        match document.insert("copy", &list.path, length, copy.as_ref()) {
            Ok(Outcome::Changed) => {
                wrote += 1;
                let inserted = &document.last_step().expect("a step").change.inserted;
                assert!(!inserted.contains("None"), "{}: {inserted}", list.path);
                assert!(!inserted.contains(": []"), "{}: {inserted}", list.path);
                assert!(document.undo());
            }
            Ok(Outcome::Unchanged) => {}
            Err(Refused::Document(_)) if may_refuse => {}
            Err(refused) => panic!("{}: {refused}", list.path),
        }
    }
    assert!(wrote > 0);
}

#[test]
fn entries_written_new_spell_only_what_they_have_to() {
    entries_written_new(open("content/combat/player/player.moves.ron", kinds::moves()), false);
    entries_written_new(open("content/combat/enemy/warrior.moves.ron", kinds::moves()), false);
    entries_written_new(open("content/lookdev/character/character.animgraph.ron", kinds::graph()), false);
    entries_written_new(open("crates/sapphire_vfx/default_effects.ron", kinds::effects()), true);
}

/// A folder of copies of real documents, gone when the test ends.
struct Copies(std::path::PathBuf);

impl Copies {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("sapphire_document_fuzz_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a temp dir");
        Self(dir)
    }
}

impl Drop for Copies {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// One edit of a property, chosen at random, that isn't a list's: what lands, or is refused with the text as it
/// was. `None` if it found nothing to try.
fn a_random_edit(document: &mut dyn AnyDocument, random: &mut Random) -> Option<Result<Outcome, Refused>> {
    let properties: Vec<_> =
        document.properties().into_iter().filter(|property| property.kind != PropertyKind::List).collect();
    let property = &properties[random.below(properties.len())];
    let ron = {
        let value = walk::get(document.value_reflect()?, &property.path).ok()?;
        let new = another_value(value, property.kind, document.registry(), random.below(16))?;
        write::canonical(new.as_ref(), document.registry()).ok()?
    };
    Some(document.set_ron("fuzz", &property.path, &ron))
}

/// Whether an undo or a redo did something. One refused because another document has a step of its own to
/// take first did nothing, and the loop that called it goes round again.
fn went(result: Result<Took, HistoryError>) -> bool {
    match result {
        Ok(took) => took.moved(),
        Err(HistoryError::Later { .. }) => false,
        Err(error) => panic!("{error}"),
    }
}

/// Undoes every document as far as it goes, set steps whole, until none can go further.
fn undo_everything(set: &mut DocumentSet, ids: &[AssetId]) {
    loop {
        let mut moved = false;
        for id in ids {
            while went(set.undo(*id)) {
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }
}

/// The shipped documents the mixed fuzz copies: two kinds of moves, a cue, a ramp and a zone's colliders.
const MIXED: [(&str, &str); 5] = [
    ("player.moves.ron", "content/combat/player/player.moves.ron"),
    ("warrior.moves.ron", "content/combat/enemy/warrior.moves.ron"),
    ("hit_heavy.cue.ron", "content/audio/hit_heavy.cue.ron"),
    ("swatch.ramp.ron", "content/samples/swatch.ramp.ron"),
    ("lantern_ward.colliders.ron", "content/zones/lantern_ward/lantern_ward.colliders.ron"),
];

/// What the mixed fuzz did, for its report.
#[derive(Debug, Default)]
struct Mixed {
    own: usize,
    set_steps: usize,
    gestures: usize,
    refused_whole: usize,
    saves: usize,
    held: usize,
}

/// Mixed steps over several documents at once (M6 T2): edits of one document, set steps across several, set
/// gestures over a few edits, undos and redos of either at random, and saves between. Whatever happens, an
/// undo or a redo is whole or refused with every text as it was, a save writes its own file alone, and at the
/// end every document undoes to the bytes it opened with, which its file holds once saved.
#[test]
fn mixed_steps_across_documents_undo_every_file_to_its_bytes() {
    let mut tally = Mixed::default();
    for seed in 1..=3_u64 {
        mixed_run(seed, &mut tally);
    }
    println!("mixed steps: {tally:?}");
    assert!(tally.set_steps > 20 && tally.saves > 10 && tally.held > 5, "the fuzz did too little: {tally:?}");
}

fn mixed_run(seed: u64, tally: &mut Mixed) {
    let copies = Copies::new(&format!("mixed_{seed}"));
    let mut set = DocumentSet::new(vec![copies.0.clone()]);
    let (mut ids, mut originals) = (Vec::new(), Vec::new());
    for (name, relative) in MIXED {
        let path = copies.0.join(name);
        std::fs::write(&path, support::read(relative)).expect("a copy");
        let kind = Kind::of(&path).expect("a kind");
        ids.push(kind.open(&mut set, &path).expect("opens"));
        originals.push(support::read(relative));
    }
    let texts = |set: &DocumentSet| -> Vec<String> {
        ids.iter().map(|id| set.any(*id).expect("open").text().to_owned()).collect()
    };
    let on_disk = |set: &DocumentSet, id: AssetId| std::fs::read(set.path(id).expect("a path")).ok();
    let mut random = Random(seed);
    for _ in 0..run_length() {
        let before = texts(&set);
        let id = ids[random.below(ids.len())];
        match random.below(10) {
            // One document's own step.
            0..=2 => {
                if let Some(Ok(Outcome::Changed)) = a_random_edit(set.edit(id).expect("open"), &mut random) {
                    tally.own += 1;
                }
            }
            // A set step: each of two to four documents takes an edit, or none does.
            3 | 4 => {
                let picked: Vec<AssetId> =
                    (0..2 + random.below(3)).map(|_| ids[random.below(ids.len())]).collect();
                let result = set.together("fuzz together", |set| {
                    for id in &picked {
                        if let Some(Err(refused)) = a_random_edit(set.edit(*id).expect("open"), &mut random) {
                            return Err(refused);
                        }
                    }
                    Ok(())
                });
                match result {
                    Ok(()) => tally.set_steps += 1,
                    Err(_) => assert_eq!(texts(&set), before, "a refused set step changed a text"),
                }
            }
            // A set gesture over a few edits, a refused one leaving its text as it was.
            5 => {
                set.begin_gesture("fuzz gesture");
                for _ in 0..1 + random.below(4) {
                    let id = ids[random.below(ids.len())];
                    let _ = a_random_edit(set.edit(id).expect("open"), &mut random);
                }
                set.end_gesture();
                tally.gestures += 1;
            }
            6 | 7 => {
                let result = if random.below(3) == 0 { set.redo(id) } else { set.undo(id) };
                if result.is_err() {
                    tally.refused_whole += 1;
                    assert_eq!(texts(&set), before, "a refused undo or redo changed a text");
                }
            }
            // A save of one: its file holds its text, and no other file moves.
            _ => {
                let others = |set: &DocumentSet| -> Vec<_> {
                    ids.iter().filter(|other| **other != id).map(|other| on_disk(set, *other)).collect()
                };
                let was = others(&set);
                set.save(id).expect("saves");
                assert_eq!(on_disk(&set, id).as_deref(), Some(set.any(id).expect("open").text().as_bytes()));
                assert_eq!(others(&set), was, "a save wrote another file");
                tally.saves += 1;
            }
        }
    }
    tally.held += set.stats().set_steps;
    undo_everything(&mut set, &ids);
    assert_eq!(texts(&set), originals, "seed {seed}: undoing everything didn't give the bytes back");
    assert!(set.save_all().is_empty());
    for (id, original) in ids.iter().zip(&originals) {
        assert_eq!(on_disk(&set, *id).as_deref(), Some(original.as_bytes()), "seed {seed}");
    }
    // Everything redone that can be, then undone again, is the same bytes once more.
    loop {
        let mut moved = false;
        for id in &ids {
            while set.redo(*id).is_ok_and(|took| took.moved()) {
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }
    undo_everything(&mut set, &ids);
    assert_eq!(texts(&set), originals, "seed {seed}: redoing and undoing again moved a byte");
}

/// Redoes every document as far as it goes, set steps whole, until none can go further.
fn redo_everything(set: &mut DocumentSet, ids: &[AssetId]) {
    loop {
        let mut moved = false;
        for id in ids {
            while went(set.redo(*id)) {
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }
}

/// The tiles the binary fuzz opens, by samples a side: small ones, and one of W12a's 64 m cells at 1 m.
const BINARY_SIDES: [u16; 4] = [9, 17, 33, 65];

/// What the binary fuzz did, for its report.
#[derive(Debug, Default)]
struct BinaryTally {
    operations: usize,
    writes: usize,
    strokes: usize,
    stamps: usize,
    set_strokes: usize,
    cancelled: usize,
    text_edits: usize,
    header_refused: usize,
    layout_refused: usize,
    undos: usize,
    saves: usize,
    takes: usize,
    conflicts: usize,
    not_tiles: usize,
    caps: usize,
}

/// How many operations one seed's binary run makes.
fn binary_run_length() -> usize {
    if full() { 600 } else { 150 }
}

/// The binary documents' fuzz (M6 T13a): region writes, strokes of a brush's discs, strokes across several tiles
/// at once (with a text document among them), undo and redo of either, the cap, saves, and takes from disk of a
/// file that moved on, whole or in conflict, or that stopped being a tile, over four tiles and a ramp. After every
/// operation, undoing everything gives each document its opening bytes and redoing everything the newest, byte for
/// byte, and undoing back to where it stood gives what it held; header writes are refused with nothing changed;
/// the cap keeps the nearest undo; and dirty is whether the bytes differ from the file's.
#[test]
fn binary_documents_undo_every_tile_to_its_bytes() {
    let mut tally = BinaryTally::default();
    for seed in 1..=4_u64 {
        binary_run(seed, &mut tally);
    }
    println!("binary documents: {tally:?}");
    assert!(
        tally.strokes > 50 && tally.set_strokes > 20 && tally.header_refused > 5 && tally.caps > 5,
        "the fuzz did too little: {tally:?}"
    );
    assert!(tally.takes > 5 && tally.conflicts > 2 && tally.not_tiles > 2, "too few takes: {tally:?}");
}

/// What a binary run keeps of each document: the bytes undo goes back to, and redo forward to.
struct Ends {
    floor: Vec<u8>,
    newest: Vec<u8>,
}

fn bytes_of(set: &DocumentSet, id: AssetId) -> Vec<u8> {
    set.file(id).expect("open").bytes().to_vec()
}

/// A random run of a brush's row, inside one channel of a tile: where it goes, and what.
fn a_row(side: usize, random: &mut Random) -> (usize, Vec<u8>) {
    let channel = random.below(tile::CHANNELS.len());
    let (y, x) = (random.below(side), random.below(side));
    let count = 1 + random.below(side - x);
    let run = tile::row_run(side, channel, x, y, count);
    (run.start, (0..run.len()).map(|_| random.next() as u8).collect())
}

/// A stamp of a disc of `radius` samples at (`cx`, `cy`), raising one channel's bytes there: its rows' runs.
fn a_disc(side: usize, channel: usize, (cx, cy): (usize, usize), radius: usize) -> Vec<(usize, usize)> {
    let mut rows = Vec::new();
    for y in cy.saturating_sub(radius)..=(cy + radius).min(side - 1) {
        let dy = y.abs_diff(cy);
        let half = (radius * radius - dy * dy).isqrt();
        let (x0, x1) = (cx.saturating_sub(half), (cx + half).min(side - 1));
        let run = tile::row_run(side, channel, x0, y, x1 - x0 + 1);
        rows.push((run.start, run.len()));
    }
    rows
}

/// A brush's stroke over one tile: discs along a path, each raising what's under it, some passing the same place
/// again. Inside a gesture already under way, its writes are that gesture's. What each disc raises is worked out
/// on the tile's `shadow`, which takes each write as well, so what the document holds is held to bytes it didn't
/// make.
fn a_stroke(
    set: &mut DocumentSet,
    (id, side): (AssetId, usize),
    shadow: &mut [u8],
    random: &mut Random,
    tally: &mut BinaryTally,
) {
    let channel = random.below(tile::CHANNELS.len());
    let radius = 1 + random.below(5);
    let mut at = (random.below(side), random.below(side));
    for _ in 0..1 + random.below(24) {
        let document = set.edit_binary(id).expect("a tile");
        let writes: Vec<(usize, Vec<u8>)> = a_disc(side, channel, at, radius)
            .into_iter()
            .map(|(start, len)| {
                (start, shadow[start..start + len].iter().map(|byte| byte.wrapping_add(1)).collect())
            })
            .collect();
        document.write_all("brush", &writes).expect("a disc inside one channel lands");
        land(shadow, &writes);
        tally.stamps += 1;
        if random.below(4) != 0 {
            at = (
                (at.0 + random.below(3)).saturating_sub(1).min(side - 1),
                (at.1 + random.below(3)).saturating_sub(1).min(side - 1),
            );
        }
    }
}

/// Lays `writes` on a tile's shadow in order, a later one winning where they overlap, as a document's
/// `write_all` promises.
fn land(shadow: &mut [u8], writes: &[(usize, Vec<u8>)]) {
    for (at, bytes) in writes {
        shadow[*at..*at + bytes.len()].copy_from_slice(bytes);
    }
}

/// Sets a document's cap on its history, text or binary.
fn limit(set: &mut DocumentSet, id: AssetId, bytes: usize) {
    match set.binary_mut(id) {
        Some(tile) => tile.set_history_limit(bytes),
        None => set.any_mut(id).expect("open").set_history_limit(bytes),
    }
}

fn binary_run(seed: u64, tally: &mut BinaryTally) {
    let copies = Copies::new(&format!("binary_{seed}"));
    let mut set = DocumentSet::new(vec![copies.0.clone()]);
    let mut random = Random(seed.wrapping_mul(0x5851_f42d));
    let mut ids = Vec::new();
    let mut sides = Vec::new();
    for (n, side) in BINARY_SIDES.into_iter().enumerate() {
        let path = copies.0.join(format!("cell_{n}.testtile"));
        std::fs::write(&path, tile::tile(side, seed * 16 + n as u64)).expect("a tile");
        ids.push(set.open_binary(&path, &tile::TILE).expect("a tile opens"));
        sides.push(usize::from(side));
        assert!(identity::sidecar_path(&path).exists(), "its sidecar is made on opening");
    }
    let ramp = copies.0.join("swatch.ramp.ron");
    std::fs::write(&ramp, support::read("content/samples/swatch.ramp.ron")).expect("a copy");
    let text = Kind::Ramp.open(&mut set, &ramp).expect("opens");
    let tiles = ids.clone();
    ids.push(text);
    let mut ends: Vec<Ends> =
        ids.iter().map(|id| Ends { floor: bytes_of(&set, *id), newest: bytes_of(&set, *id) }).collect();
    // Each tile's bytes as the writes that landed make them, apart from the document: what a write, a stroke or a
    // stroke across cells leaves is held to it, and anything else (undo, redo, a take) sets it from the document.
    let mut shadows: Vec<Vec<u8>> = tiles.iter().map(|id| bytes_of(&set, *id)).collect();
    let on_disk =
        |set: &DocumentSet, id: AssetId| std::fs::read(set.path(id).expect("a path")).expect("a file");
    for _ in 0..binary_run_length() {
        let pick = random.below(tiles.len());
        let (id, side) = (tiles[pick], sides[pick]);
        let mut capped = None;
        let operation = random.below(12);
        match operation {
            // A write of its own: a brush's row, or now and then the header, or across two channels.
            0..=2 => {
                let before = bytes_of(&set, id);
                let document = set.binary_mut(id).expect("a tile");
                match random.below(8) {
                    0 => {
                        let at = random.below(tile::HEADER);
                        let refused = document.write("fuzz", at, &[0xff; 3]);
                        assert!(matches!(refused, Err(WriteRefused::NotWritable { .. })), "{refused:?}");
                        assert_eq!(document.bytes(), before, "a refused write changed a byte");
                        tally.header_refused += 1;
                    }
                    1 => {
                        let end = tile::channel(side, 0).end;
                        let refused = document.write("fuzz", end - 2, &[1, 2, 3, 4]);
                        assert!(matches!(refused, Err(WriteRefused::Layout { .. })), "{refused:?}");
                        assert_eq!(document.bytes(), before, "a refused write changed a byte");
                        tally.layout_refused += 1;
                    }
                    // Two rows as one edit, which may overlap: the later wins.
                    2 => {
                        let writes = [a_row(side, &mut random), a_row(side, &mut random)];
                        document.write_all("fuzz", &writes).expect("rows land");
                        land(&mut shadows[pick], &writes);
                        tally.writes += 1;
                    }
                    _ => {
                        let (at, bytes) = a_row(side, &mut random);
                        document.write("fuzz", at, &bytes).expect("a row lands");
                        land(&mut shadows[pick], &[(at, bytes)]);
                        tally.writes += 1;
                    }
                }
            }
            // A stroke of one tile's own.
            3 | 4 => {
                set.binary_mut(id).expect("a tile").begin_gesture("stroke");
                a_stroke(&mut set, (id, side), &mut shadows[pick], &mut random, tally);
                set.binary_mut(id).expect("a tile").end_gesture();
                tally.strokes += 1;
            }
            // A stroke across cells: several tiles, and sometimes the ramp, one set step.
            5 => {
                let stood = shadows.clone();
                set.begin_gesture("stroke across cells");
                for _ in 0..2 + random.below(3) {
                    let other = random.below(tiles.len());
                    a_stroke(&mut set, (tiles[other], sides[other]), &mut shadows[other], &mut random, tally);
                }
                if random.below(3) == 0
                    && let Some(Ok(Outcome::Changed)) =
                        a_random_edit(set.edit(text).expect("open"), &mut random)
                {
                    tally.text_edits += 1;
                }
                // Now and then let go of, which takes every tile back to where the stroke found it.
                if random.below(5) == 0 {
                    set.cancel_gesture();
                    shadows = stood;
                    tally.cancelled += 1;
                } else {
                    set.end_gesture();
                }
                tally.set_strokes += 1;
            }
            6 | 7 => {
                let which = ids[random.below(ids.len())];
                let result = if random.below(3) == 0 { set.redo(which) } else { set.undo(which) };
                assert!(
                    !matches!(result, Err(HistoryError::Gone { .. })),
                    "nothing here is bound: {result:?}"
                );
                tally.undos += 1;
            }
            // A save of one: its file holds its bytes, and no other file moves.
            8 => {
                let which = ids[random.below(ids.len())];
                let others: Vec<_> =
                    ids.iter().filter(|other| **other != which).map(|o| on_disk(&set, *o)).collect();
                set.save(which).expect("saves");
                assert_eq!(on_disk(&set, which), bytes_of(&set, which));
                let now: Vec<_> =
                    ids.iter().filter(|other| **other != which).map(|o| on_disk(&set, *o)).collect();
                assert_eq!(now, others, "a save wrote another file");
                tally.saves += 1;
            }
            // The file moved on: another tile, taken whole if nothing would be lost and in conflict if it would; or
            // bytes that aren't a tile, which wait and are never taken.
            9 => {
                let path = set.path(id).expect("a path").to_owned();
                let was = on_disk(&set, id);
                let before = bytes_of(&set, id);
                let dirty = set.is_dirty(id);
                if random.below(4) == 0 {
                    std::fs::write(&path, b"half a tile").expect("written");
                    let noticed = set.refresh();
                    assert!(noticed.is_empty(), "{noticed:?}");
                    assert_eq!(bytes_of(&set, id), before);
                    assert_eq!(set.is_dirty(id), dirty);
                    std::fs::write(&path, &was).expect("put back");
                    tally.not_tiles += 1;
                } else {
                    let mut theirs = was.clone();
                    let (at, bytes) = a_row(side, &mut random);
                    theirs[at..at + bytes.len()].copy_from_slice(&bytes);
                    std::fs::write(&path, &theirs).expect("written");
                    let noticed = set.refresh();
                    if theirs == was || theirs == before {
                        assert!(noticed.is_empty(), "{noticed:?}");
                    } else if dirty {
                        assert_eq!(noticed, [Noticed::Conflict { id }]);
                        assert_eq!(set.conflict(id), Some(theirs.as_slice()));
                        assert!(
                            matches!(set.save(id), Err(SetError::ChangedOnDisk { .. })),
                            "a save loses neither"
                        );
                        assert_eq!(on_disk(&set, id), theirs);
                        assert!(set.rebase(id).is_none(), "nothing is laid back by range");
                        if random.below(2) == 0 {
                            assert!(set.keep_mine(id));
                            set.save(id).expect("saves over theirs");
                            assert_eq!(on_disk(&set, id), before);
                        } else {
                            assert!(set.take_disk(id));
                            assert_eq!(bytes_of(&set, id), theirs);
                        }
                        tally.conflicts += 1;
                    } else {
                        assert_eq!(noticed, [Noticed::Taken { id }]);
                        assert_eq!(bytes_of(&set, id), theirs);
                    }
                    tally.takes += 1;
                }
            }
            // The cap: the nearest undo stays, and the oldest go whole.
            10 => {
                let which = ids[random.below(ids.len())];
                let document = set.file(which).expect("open");
                let (nearest, (held, steps), forgotten) =
                    (document.undo_id(), document.history(), document.forgotten());
                // Down to a step, or partway, which lets the oldest go whole and keeps the rest.
                let cap = if random.below(2) == 0 { 1 } else { 1 + random.below(held.max(1)) };
                limit(&mut set, which, cap);
                let document = set.file(which).expect("open");
                assert_eq!(document.undo_id(), nearest, "the cap kept the nearest undo");
                let (now_held, now_steps) = document.history();
                assert!(
                    now_held <= cap || now_steps <= 1,
                    "over its cap: {now_held} of {cap} in {now_steps} steps"
                );
                if cap == 1 {
                    assert_eq!(now_steps, steps.min(1));
                }
                assert!(now_steps <= steps);
                assert!(document.forgotten() >= forgotten);
                if nearest.is_some() && document.forgotten() > forgotten {
                    assert!(document.why_no_undo().is_none(), "the nearest undo is still there");
                }
                limit(&mut set, which, HISTORY_LIMIT);
                capped = Some(which);
                tally.caps += 1;
            }
            _ => {
                if let Some(Ok(Outcome::Changed)) = a_random_edit(set.edit(text).expect("open"), &mut random)
                {
                    tally.text_edits += 1;
                }
            }
        }
        tally.operations += 1;
        // A write or a stroke leaves each tile as its shadow says; anything else is the document's to say.
        for (id, shadow) in tiles.iter().zip(&mut shadows) {
            if operation <= 5 {
                assert!(
                    bytes_of(&set, *id) == *shadow,
                    "seed {seed}: a write didn't land the bytes it was given"
                );
            } else {
                *shadow = bytes_of(&set, *id);
            }
        }
        // Dirty is the bytes against the file's.
        for id in &tiles {
            assert_eq!(set.is_dirty(*id), on_disk(&set, *id) != bytes_of(&set, *id), "seed {seed}: dirty");
        }
        for (n, (id, end)) in ids.iter().zip(&mut ends).enumerate() {
            if set.file(*id).expect("open").redo_id().is_none() {
                end.newest = shadows.get(n).cloned().unwrap_or_else(|| bytes_of(&set, *id));
            }
        }
        hold_the_ends(&mut set, &ids, &mut ends, capped, seed);
    }
    assert!(set.save_all().is_empty());
    for id in &ids {
        assert_eq!(on_disk(&set, *id), bytes_of(&set, *id), "seed {seed}: saved whole");
    }
    assert_eq!(set.dirty(), Vec::<AssetId>::new());
}

/// Undoes everything, holding each document to its floor, then redoes everything, holding each to its newest, then
/// undoes back to where each stood. A document the cap has just let go of steps in has a new floor and newest, which
/// this takes: the others' stay.
fn hold_the_ends(
    set: &mut DocumentSet,
    ids: &[AssetId],
    ends: &mut [Ends],
    capped: Option<AssetId>,
    seed: u64,
) {
    let stood: Vec<_> =
        ids.iter().map(|id| (set.file(*id).expect("open").undo_id(), bytes_of(set, *id))).collect();
    undo_everything(set, ids);
    for (id, end) in ids.iter().zip(ends.iter_mut()) {
        if capped == Some(*id) {
            end.floor = bytes_of(set, *id);
        }
        assert!(
            bytes_of(set, *id) == end.floor,
            "seed {seed}: undoing everything didn't give the opening bytes"
        );
    }
    redo_everything(set, ids);
    for (id, end) in ids.iter().zip(ends.iter_mut()) {
        if capped == Some(*id) {
            end.newest = bytes_of(set, *id);
        }
        assert!(
            bytes_of(set, *id) == end.newest,
            "seed {seed}: redoing everything didn't give the newest bytes"
        );
    }
    loop {
        let mut moved = false;
        for (id, (undo_id, _)) in ids.iter().zip(&stood) {
            while set.file(*id).expect("open").undo_id() != *undo_id && went(set.undo(*id)) {
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }
    for (id, (_, bytes)) in ids.iter().zip(&stood) {
        assert!(bytes_of(set, *id) == *bytes, "seed {seed}: undoing back to where it stood moved a byte");
    }
}

/// What a stroke holds (M6 T13a), on a tile of a 64 m cell at 1 m (65 samples a side): a 10 m brush's dab on the
/// heights, one run a row of its disc, and a stroke of dabs a metre apart across the whole tile, passing twice,
/// whose rows meet end to end in the row-major channel and are one run.
#[test]
fn what_a_stroke_holds() {
    let copies = Copies::new("stroke_cost");
    let path = copies.0.join("cell.testtile");
    std::fs::write(&path, tile::tile(65, 1)).expect("a tile");
    let mut set = DocumentSet::new(vec![copies.0.clone()]);
    let id = set.open_binary(&path, &tile::TILE).expect("opens");
    let dab = |set: &mut DocumentSet, at: (usize, usize)| {
        let document = set.binary_mut(id).expect("a tile");
        let writes: Vec<(usize, Vec<u8>)> = a_disc(65, 0, at, 5)
            .into_iter()
            .map(|(start, len)| {
                (start, document.bytes()[start..start + len].iter().map(|b| b.wrapping_add(1)).collect())
            })
            .collect();
        document.write_all("brush", &writes).expect("lands");
    };
    let held = |set: &DocumentSet| {
        let step = set.binary(id).expect("a tile").last_step().expect("a step").clone();
        let bytes: usize = step.runs.iter().map(|run| run.old.len()).sum();
        (step.runs.len(), bytes, step.bytes())
    };
    dab(&mut set, (32, 32));
    let one = held(&set);
    set.binary_mut(id).expect("a tile").begin_gesture("stroke");
    for pass in 0..2 {
        for x in 0..65 {
            dab(&mut set, (if pass == 0 { x } else { 64 - x }, 32));
        }
    }
    set.binary_mut(id).expect("a tile").end_gesture();
    let across = held(&set);
    println!(
        "a 10 m dab: {one:?}; a stroke across the tile, twice: {across:?} (runs, old bytes, held bytes)"
    );
    assert_eq!((one.0, one.1), (11, 81 * 2), "a disc of 81 samples, a run a row");
    assert_eq!((across.0, across.1), (1, 11 * 65 * 2), "eleven whole rows, end to end");
    assert!(across.2 < 2 * across.1 + 200, "old and new, and a few words: {across:?}");
}
