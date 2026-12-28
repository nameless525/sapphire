//! Steps of several documents at once (M6 T2): each document keeps its own history, which still says what's
//! unsaved of its own file, and a set step over them is undone and redone whole or not at all. A zone's
//! placement moves with the colliders it names.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::{env, fs, process};

use sapphire_assets::AssetId;
use sapphire_colliders::{ColliderDocument, Rotation};
use sapphire_document::{
    DocumentSet, HistoryError, Journal, Kind, Outcome, PropertyPath, Refused, Took, ZoneEditError,
    edit_with_colliders,
};
use sapphire_math::{Vec3, det};
use sapphire_zone::ZoneDocument;

use crate::support::read;

const PLAYER: &str = "content/combat/player/player.moves.ron";
const CUE: &str = "content/audio/hit_heavy.cue.ron";

struct TestDir(PathBuf);

impl TestDir {
    fn new(name: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = env::temp_dir().join(format!("sapphire_set_steps_{name}_{}_{unique}", process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("a temp dir");
        Self(dir)
    }

    fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, text).expect("a test file");
        path
    }

    fn set(&self) -> DocumentSet {
        DocumentSet::new(vec![self.0.clone()])
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn open(set: &mut DocumentSet, path: &Path) -> AssetId {
    Kind::of(path).expect("a kind").open(set, path).expect("opens")
}

fn path(text: &str) -> PropertyPath {
    text.parse().expect("a path")
}

fn text(set: &DocumentSet, id: AssetId) -> String {
    set.any(id).expect("open").text().to_owned()
}

/// The set's gesture count (M6 T20) moves when a set gesture begins, ends or is cancelled, when `together` makes
/// one of its own and when a save ends one; an end with none under way leaves it as it was.
#[test]
fn the_gesture_count_moves_on_every_set_gesture_begun_or_ended() {
    let dir = TestDir::new("gestures");
    let mut set = dir.set();
    let moves = open(&mut set, &dir.write("a.moves.ron", &read(PLAYER)));
    let start = set.gestures();
    set.end_gesture();
    assert_eq!(set.gestures(), start, "an end with none under way");
    set.begin_gesture("one");
    assert_eq!(set.gestures(), start + 1, "a begin");
    set.end_gesture();
    assert_eq!(set.gestures(), start + 2, "an end");
    set.begin_gesture("two");
    set.edit(moves).expect("open").set_ron("two", &path("moves[0].startup"), "9").expect("an edit");
    assert!(set.cancel_gesture(), "taken back");
    assert_eq!(set.gestures(), start + 4, "a cancel");
    set.together("three", |set| {
        set.edit(moves).expect("open").set_ron("three", &path("moves[0].startup"), "8")
    })
    .expect("lands");
    assert_eq!(set.gestures(), start + 6, "together's own begin and end");
    set.begin_gesture("four");
    set.save(moves).expect("saves");
    assert_eq!(set.gestures(), start + 8, "a save ends the gesture under way");
    set.end_gesture();
    assert_eq!(set.gestures(), start + 8, "nothing under way after the save");
}

/// A moves file and a cue, each with one edit made as one set step.
fn two_with_a_set_step(dir: &TestDir) -> (DocumentSet, AssetId, AssetId) {
    let mut set = dir.set();
    let moves = open(&mut set, &dir.write("a.moves.ron", &read(PLAYER)));
    let cue = open(&mut set, &dir.write("b.cue.ron", &read(CUE)));
    set.together("both", |set| {
        set.edit(moves).expect("open").set_ron("both", &path("moves[0].startup"), "9")?;
        set.edit(cue).expect("open").set_ron("both", &path("volume_db[0]"), "-2.0")
    })
    .expect("lands");
    (set, moves, cue)
}

/// Undo of either document takes back both, redo brings both back, and each file saved alone keeps its own
/// undo, which is what the per-file save and the journal count.
#[test]
fn a_set_step_undoes_whole_from_either_document_and_each_saves_alone() {
    let dir = TestDir::new("whole");
    let (mut set, moves, cue) = two_with_a_set_step(&dir);
    let step = set.set_step(cue, false).expect("a set step").clone();
    assert_eq!(step.label, "both");
    assert_eq!(step.parts.len(), 2);
    assert_eq!(set.set_step(moves, false), Some(&step), "the same step from either side");
    assert_eq!(set.stats().set_steps, 1);
    let edited = (text(&set, moves), text(&set, cue));

    set.save(cue).expect("saves");
    assert!(!set.is_dirty(cue) && set.is_dirty(moves), "a save is of its own file");
    assert_eq!(set.undo(moves), Ok(Took::Step));
    assert_eq!(text(&set, moves), read(PLAYER));
    assert_eq!(text(&set, cue), read(CUE), "the cue's part went too");
    assert!(set.is_dirty(cue), "the cue saved its edit, so taking it back is unsaved");
    assert!(!set.is_dirty(moves));
    assert_eq!(set.redo(cue), Ok(Took::Step));
    assert_eq!((text(&set, moves), text(&set, cue)), edited);
    assert!(!set.is_dirty(cue), "back to what it saved");
}

/// A document's own later edit goes first: the set step waits for it, saying which, and nothing moves.
#[test]
fn a_set_step_waits_for_a_documents_own_later_edits() {
    let dir = TestDir::new("waits");
    let (mut set, moves, cue) = two_with_a_set_step(&dir);
    set.edit(cue).expect("open").set_ron("own", &path("volume_db[0]"), "-2.5").expect("lands");
    let (moves_text, cue_text) = (text(&set, moves), text(&set, cue));
    match set.undo(moves) {
        Err(HistoryError::Later { label, path, redo: false }) => {
            assert_eq!(label, "both");
            assert!(path.ends_with("b.cue.ron"), "{}", path.display());
        }
        other => panic!("{other:?}"),
    }
    assert_eq!((text(&set, moves), text(&set, cue)), (moves_text, cue_text));
    assert_eq!(set.undo(cue), Ok(Took::Step), "the cue's own goes first");
    assert_eq!(set.undo(moves), Ok(Took::Step), "then both");
    assert_eq!((text(&set, moves), text(&set, cue)), (read(PLAYER), read(CUE)));
}

/// A set step that isn't bound, whose part in another document is gone from where undo or redo would find it,
/// goes in this document alone and names what it left: whether a new edit cleared the other's redo, the other
/// closed, or its part was taken on its own. It never sticks.
#[test]
fn a_set_step_that_cant_be_whole_falls_apart_and_says_what_it_left() {
    let dir = TestDir::new("apart");
    let (mut set, moves, cue) = two_with_a_set_step(&dir);
    assert_eq!(set.undo(cue), Ok(Took::Step));
    set.edit(cue).expect("open").set_ron("branch", &path("volume_db[0]"), "-1.5").expect("lands");
    match set.redo(moves) {
        Ok(Took::Apart { label, left }) => {
            assert_eq!(label, "both");
            assert!(left.len() == 1 && left[0].ends_with("b.cue.ron"), "{left:?}");
        }
        other => panic!("{other:?}"),
    }
    assert!(text(&set, moves).contains("startup: 9"), "the moves' part went alone");
    assert_eq!(set.stats().set_steps, 0, "and the step with it");

    let (mut set, moves, cue) = two_with_a_set_step(&TestDir::new("closed"));
    assert!(set.close(cue));
    assert!(matches!(set.undo(moves), Ok(Took::Apart { .. })));
    assert_eq!(text(&set, moves), read(PLAYER));
    assert_eq!(set.stats().set_steps, 0);

    // One part undone on its own, past the set: the other no longer waits on it either way.
    let (mut set, moves, cue) = two_with_a_set_step(&TestDir::new("alone"));
    assert!(set.any_mut(cue).expect("open").undo());
    assert!(matches!(set.undo(moves), Ok(Took::Apart { .. })), "not stuck behind a part already gone");
    assert_eq!((text(&set, moves), text(&set, cue)), (read(PLAYER), read(CUE)));
    assert_eq!(set.redo(moves), Ok(Took::Step), "each as its own from here");
}

/// A gesture of the set's over several frames is one step in each document it edited, and one set step; one
/// that edited only one document is that document's own; a refused edit inside `together` takes back what it
/// did and leaves the gesture's earlier frames.
#[test]
fn a_set_gesture_is_one_step_and_a_refused_edit_inside_it_takes_back_only_itself() {
    let dir = TestDir::new("gesture");
    let mut set = dir.set();
    let moves = open(&mut set, &dir.write("a.moves.ron", &read(PLAYER)));
    let cue = open(&mut set, &dir.write("b.cue.ron", &read(CUE)));
    set.begin_gesture("drag");
    for frame in 1..=5 {
        set.edit(moves)
            .expect("open")
            .set_ron("drag", &path("moves[0].startup"), &frame.to_string())
            .unwrap();
        set.edit(cue).expect("open").set_ron("drag", &path("volume_db[0]"), &format!("-0.{frame}")).unwrap();
    }
    let (moves_text, cue_text) = (text(&set, moves), text(&set, cue));
    let refused: Result<Outcome, Refused> = set.together("frame", |set| {
        set.edit(moves).expect("open").set_ron("drag", &path("moves[0].startup"), "7")?;
        set.edit(cue).expect("open").set_ron("drag", &path("volume_db[0]"), "\"loud\"")
    });
    assert!(refused.is_err());
    assert_eq!((text(&set, moves), text(&set, cue)), (moves_text, cue_text), "the frame went, whole");
    assert!(set.in_gesture(), "and the gesture goes on");
    set.end_gesture();
    assert_eq!(set.any(moves).expect("open").history().1, 1, "five frames are one step");
    assert_eq!(set.stats().set_steps, 1);
    assert_eq!(set.undo(cue), Ok(Took::Step));
    assert_eq!((text(&set, moves), text(&set, cue)), (read(PLAYER), read(CUE)));

    set.begin_gesture("alone");
    set.edit(cue).expect("open").set_ron("alone", &path("volume_db[0]"), "-2.0").unwrap();
    set.end_gesture();
    assert_eq!(set.set_step(cue, false), None, "one document's is its own");
}

/// A zone of two posts, each naming its collider, and a crate naming none.
fn zone_and_colliders(dir: &TestDir) -> (DocumentSet, AssetId, PathBuf) {
    const COLLIDERS: &str = "0aec06e8-ef8a-4f60-8dce-1e159cc277fa";
    const PREFAB: &str = "1ff3290e-5fa9-4f61-b891-2ca6d76b285f";
    let colliders = dir.write(
        "yard.colliders.ron",
        r#"(
    type: "sapphire::colliders::ColliderDocument",
    version: 1,
    data: (
        colliders: [
            (name: "ground", shape: Box(half_extents: (24.0, 0.5, 24.0)), position: (0.0, -0.5, 0.0)),
            // The posts.
            (name: "post_a", shape: Box(half_extents: (0.5, 2.0, 0.5)), position: (-6.0, 2.0, -6.0)),
            (name: "post_b", shape: Box(half_extents: (0.5, 2.0, 0.5)), position: (6.35, 2.0, -6.0)),
        ],
    ),
)
"#,
    );
    fs::write(
        sapphire_document::identity::sidecar_path(&colliders),
        sapphire_document::identity::sidecar_text(COLLIDERS.parse().expect("an ID"), Some("Colliders(())")),
    )
    .expect("a sidecar");
    let zone = dir.write(
        "yard.zone.ron",
        &format!(
            r#"(
    type: "sapphire::zone::ZoneDocument",
    version: 2,
    data: (
        grid: (cell_size: 16.0),
        placements: [
            (id: "3fa91c07", prefab: "{PREFAB}", at: (-6.0, 0.0, -6.0), colliders: ["post_a"]),
            (id: "8b2e5d40", prefab: "{PREFAB}", at: (6.35, 0.0, -6.0), colliders: ["post_b"]),
            (id: "c41d0a9f", prefab: "{PREFAB}", at: (0.0, 0.0, 3.0)),
        ],
        colliders: Some("{COLLIDERS}"),
    ),
)
"#
        ),
    );
    let mut set = dir.set();
    let id = open(&mut set, &zone);
    (set, id, colliders)
}

fn collider_at(set: &DocumentSet, colliders: &Path, name: &str) -> [f32; 3] {
    let id = set.ids().find(|id| set.path(*id) == Some(colliders)).expect("open");
    let document = set.get::<ColliderDocument>(id).and_then(|document| document.value()).expect("reads");
    document.colliders.iter().find(|entry| entry.name == name).expect("named").position
}

/// A placement moved takes the colliders it names with it, by as far and to the bit, in one step of the two
/// documents that undo takes back whole; one that names none moves alone; a zone the edit's refused by leaves
/// both as they were.
#[test]
fn a_placement_moves_with_the_colliders_it_names() {
    let dir = TestDir::new("placement");
    let (mut set, zone, colliders) = zone_and_colliders(&dir);
    let original_colliders = fs::read_to_string(&colliders).expect("reads");
    let original_zone = text(&set, zone);
    let moved = edit_with_colliders(&mut set, zone, "move a placement", |zone| {
        zone.set_spelled("move a placement", &path("placements[1].at[0]"), "6.4")
    });
    assert!(matches!(moved, Ok(Outcome::Changed)), "{moved:?}");
    assert_eq!(collider_at(&set, &colliders, "post_b"), [6.4, 2.0, -6.0], "6.35 + 0.05 is 6.4, to the bit");
    assert_eq!(collider_at(&set, &colliders, "post_a"), [-6.0, 2.0, -6.0]);
    assert_eq!(set.stats().set_steps, 1);
    let colliders_id = set.ids().find(|id| *id != zone).expect("opened by the move");
    assert!(text(&set, colliders_id).contains("// The posts."), "its comments stay");

    // Three placements at once: one step of the zone, and of the colliders for the two that name some.
    let three = edit_with_colliders(&mut set, zone, "raise three", |zone| {
        for index in 0..3 {
            zone.set_spelled("raise three", &path(&format!("placements[{index}].at[1]")), "1.0")?;
        }
        Ok(Outcome::Changed)
    });
    assert!(three.is_ok(), "{three:?}");
    assert_eq!(collider_at(&set, &colliders, "post_a"), [-6.0, 3.0, -6.0]);
    assert_eq!(set.zone_value(zone).placements[2].at, [0.0, 1.0, 3.0]);
    assert_eq!(set.undo(zone), Ok(Took::Step), "three placements are one undo");
    assert_eq!(collider_at(&set, &colliders, "post_a"), [-6.0, 2.0, -6.0]);
    assert_eq!(set.zone_value(zone).placements[2].at, [0.0, 0.0, 3.0]);

    // A placement with no colliders moves alone, as its document's own step.
    edit_with_colliders(&mut set, zone, "move the crate", |zone| {
        zone.set_spelled("move the crate", &path("placements[2].at[2]"), "4.0")
    })
    .expect("lands");
    assert_eq!(set.set_step(zone, false), None);

    // A zone that refuses the edit: nothing moves.
    let before = (text(&set, zone), text(&set, colliders_id));
    let refused = edit_with_colliders(&mut set, zone, "move it far", |zone| {
        zone.set_spelled("move it far", &path("placements[1].at[0]"), "1e9")
    });
    assert!(matches!(refused, Err(ZoneEditError::Refused(_))), "{refused:?}");
    assert_eq!((text(&set, zone), text(&set, colliders_id)), before);

    while set.undo(zone) == Ok(Took::Step) {}
    assert_eq!(text(&set, zone), original_zone);
    assert_eq!(text(&set, colliders_id), original_colliders);
}

/// A set of several entries' fields by their places (M6 T12d: a drag of several objects is one) carries each one's
/// colliders as an edit of unknown reach does, looking at no placement but those it names, before and after; one of them refused takes the others back, byte for byte.
#[test]
fn a_set_by_places_carries_each_entry_it_names_alone() {
    use sapphire_document::zone::{Spelled, placed_entries, spell_with_colliders};
    let spelled = |entries: [(&str, usize, &str); 2]| -> Vec<Spelled> {
        entries
            .into_iter()
            .map(|(id, at, literal)| Spelled {
                path: path(&format!("placements[\"{id}\"].at[1]")),
                place: Some(path(&format!("placements[{at}].at[1]"))),
                literal: literal.to_owned(),
            })
            .collect()
    };
    let dir = TestDir::new("by_places");
    let (mut set, zone, colliders) = zone_and_colliders(&dir);
    let placed = placed_entries();
    let raised = spell_with_colliders(
        &mut set,
        zone,
        "raise two",
        None,
        &spelled([("3fa91c07", 0, "1.0"), ("8b2e5d40", 1, "1.5")]),
    );
    assert!(matches!(raised, Ok(Outcome::Changed)), "{raised:?}");
    assert_eq!(placed_entries() - placed, 4, "the two entries named, before and after");
    assert_eq!(collider_at(&set, &colliders, "post_a"), [-6.0, 3.0, -6.0]);
    assert_eq!(collider_at(&set, &colliders, "post_b"), [6.35, 3.5, -6.0]);
    let colliders_id = set.ids().find(|id| *id != zone).expect("opened by the move");

    // The same sets as an edit of unknown reach make the same texts.
    let other = TestDir::new("by_places_whole");
    let (mut whole, whole_zone, _) = zone_and_colliders(&other);
    edit_with_colliders(&mut whole, whole_zone, "raise two", |zone| {
        zone.set_spelled("raise two", &path("placements[\"3fa91c07\"].at[1]"), "1.0")?;
        zone.set_spelled("raise two", &path("placements[\"8b2e5d40\"].at[1]"), "1.5")
    })
    .expect("lands");
    let whole_colliders = whole.ids().find(|id| *id != whole_zone).expect("opened by the move");
    assert_eq!(text(&set, zone), text(&whole, whole_zone));
    assert_eq!(text(&set, colliders_id), text(&whole, whole_colliders));

    // In a gesture, the second refused: the first, and its collider, taken back byte for byte.
    set.begin_gesture("drag two");
    spell_with_colliders(
        &mut set,
        zone,
        "drag two",
        None,
        &spelled([("3fa91c07", 0, "2.0"), ("8b2e5d40", 1, "2.0")]),
    )
    .expect("lands");
    let before = (text(&set, zone), text(&set, colliders_id));
    let refused = spell_with_colliders(
        &mut set,
        zone,
        "drag two",
        None,
        &spelled([("3fa91c07", 0, "2.5"), ("8b2e5d40", 1, "1e9")]),
    );
    assert!(matches!(refused, Err(ZoneEditError::Refused(_))), "{refused:?}");
    assert_eq!((text(&set, zone), text(&set, colliders_id)), before, "taken back byte for byte");
    set.end_gesture();
    assert_eq!(collider_at(&set, &colliders, "post_a"), [-6.0, 4.0, -6.0]);
    assert_eq!(set.undo(zone), Ok(Took::Step), "the gesture one step");
    assert_eq!(collider_at(&set, &colliders, "post_a"), [-6.0, 3.0, -6.0]);
}

/// A drag is a set gesture of many frames, each frame's edit a `together` of its own: each document's log of changes,
/// what a failed frame is taken back along, is let go when the frame's edit returns, so the log never holds more
/// than one frame's however long the drag (M6 T12d). A frame refused at its second entry, after 19 frames let go of,
/// still takes its first back byte for byte.
#[test]
fn a_drags_log_of_changes_is_let_go_with_each_frame() {
    use sapphire_document::zone::{Spelled, spell_with_colliders};
    let dir = TestDir::new("drag_log");
    let (mut set, zone, colliders) = zone_and_colliders(&dir);
    let before = text(&set, zone);
    let raise = |first: &str, second: &str| {
        [("3fa91c07", 0, first), ("8b2e5d40", 1, second)].map(|(id, at, literal)| Spelled {
            path: path(&format!("placements[\"{id}\"].at[1]")),
            place: Some(path(&format!("placements[{at}].at[1]"))),
            literal: literal.to_owned(),
        })
    };
    set.begin_gesture("drag");
    for frame in 0..40 {
        let literal = format!("{}.5", frame % 7);
        let second = if frame == 20 { "1e9" } else { &literal };
        let was = set.ids().map(|id| (id, text(&set, id))).collect::<Vec<_>>();
        let landed = spell_with_colliders(&mut set, zone, "drag", None, &raise(&literal, second));
        if frame == 20 {
            assert!(matches!(landed, Err(ZoneEditError::Refused(_))), "{landed:?}");
            assert_eq!(set.ids().map(|id| (id, text(&set, id))).collect::<Vec<_>>(), was, "byte for byte");
        } else {
            landed.expect("lands");
        }
        let colliders_id = set.ids().find(|id| *id != zone).expect("opened by the move");
        let logged = (
            set.get::<ZoneDocument>(zone).expect("open").logged(),
            set.get::<ColliderDocument>(colliders_id).expect("open").logged(),
        );
        // The first frame's documents joined the gesture in its edit, with nothing to mark: let go with the next.
        let most = if frame == 0 { 2 } else { 0 };
        assert!(logged.0 <= most && logged.1 <= most, "frame {frame}: {logged:?}");
    }
    set.end_gesture();
    assert_eq!(set.undo(zone), Ok(Took::Step), "the drag one step");
    assert_eq!(text(&set, zone), before);
    assert_eq!(collider_at(&set, &colliders, "post_a"), [-6.0, 2.0, -6.0], "and its collider");
}

/// A placement's step with its colliders is bound: with the colliders' part gone (their document closed, or that
/// part undone on its own), undo of the zone refuses, naming the colliders, rather than leave the placement where
/// its colliders aren't. A save of the zone knows the colliders go with it.
#[test]
fn a_placement_and_its_colliders_never_go_apart() {
    for how in ["closed", "undone alone"] {
        let dir = TestDir::new("bound");
        let (mut set, zone, colliders) = zone_and_colliders(&dir);
        edit_with_colliders(&mut set, zone, "move a placement", |zone| {
            zone.set_spelled("move a placement", &path("placements[1].at[0]"), "6.4")
        })
        .expect("lands");
        let colliders_id = set.ids().find(|id| *id != zone).expect("opened by the move");
        assert!(set.set_step(zone, false).expect("a set step").bound);
        assert_eq!(set.joined(zone), [colliders_id], "what a save of the zone takes with it");
        let moved = text(&set, zone);
        if how == "closed" {
            assert!(set.close(colliders_id));
        } else {
            assert!(set.any_mut(colliders_id).expect("open").undo());
        }
        match set.undo(zone) {
            Err(HistoryError::Gone { label, path, redo: false }) => {
                assert_eq!(label, "move a placement");
                assert_eq!(path, colliders, "{how}");
            }
            other => panic!("{how}: {other:?}"),
        }
        assert_eq!(text(&set, zone), moved, "{how}: the placement stays where its collider was put");
    }
}

/// A placement taken out shifts those after it, so a place before and after needn't be one placement: nothing
/// moves, even where the one now at a place names the same collider as the one that was.
#[test]
fn a_placement_added_or_taken_out_moves_no_collider() {
    let dir = TestDir::new("shifted");
    let (mut set, zone, colliders) = zone_and_colliders(&dir);
    let before = fs::read_to_string(&colliders).expect("reads");
    set.edit(zone)
        .expect("open")
        .set_ron("both name a", &path("placements[1].colliders[0]"), "\"post_a\"")
        .expect("lands");
    let taken = edit_with_colliders(&mut set, zone, "take one out", |zone| {
        zone.remove_entry("take one out", &path("placements[0]"))
    });
    assert!(taken.is_ok(), "{taken:?}");
    assert_eq!(set.zone_value(zone).placements.len(), 2);
    assert!(set.ids().all(|id| id == zone), "the colliders weren't opened, so nothing moved");
    assert!(set.save_all().is_empty());
    assert_eq!(fs::read_to_string(&colliders).expect("reads"), before);
}

/// A placement copied takes the ID it's given and names copies of its colliders, standing where its stand, under
/// fresh names; taken out, it takes with it the colliders only it named. Each is one step of the two documents,
/// which undo takes back whole (M6 T9b).
#[test]
fn a_placement_copied_or_taken_out_keeps_its_colliders_in_step() {
    let dir = TestDir::new("copied");
    let (mut set, zone, colliders) = zone_and_colliders(&dir);
    let (original_zone, original_colliders) =
        (text(&set, zone), fs::read_to_string(&colliders).expect("reads"));
    let post_b = path(r#"placements["8b2e5d40"]"#);
    let made = sapphire_document::zone::duplicate(
        &mut set,
        zone,
        "duplicate",
        std::slice::from_ref(&post_b),
        &["5e6f7a8b".to_owned()],
    )
    .expect("copied");
    assert_eq!(made.ids, ["5e6f7a8b"]);
    assert_eq!(made.paths, [path(r#"placements["5e6f7a8b"]"#)]);
    let copy = set.zone_value(zone).placements.last().expect("appended").clone();
    assert_eq!((copy.at, copy.colliders), ([6.35, 0.0, -6.0], vec!["post_b-2".to_owned()]));
    assert_eq!(collider_at(&set, &colliders, "post_b-2"), [6.35, 2.0, -6.0]);
    assert_eq!(collider_at(&set, &colliders, "post_b"), [6.35, 2.0, -6.0], "the first's stays");
    let colliders_id = set.ids().find(|id| *id != zone).expect("opened by the copy");
    assert_eq!(set.undo(zone), Ok(Took::Step), "one step");
    assert_eq!(
        (text(&set, zone), text(&set, colliders_id)),
        (original_zone.clone(), original_colliders.clone())
    );
    let taken = sapphire_document::zone::duplicate(
        &mut set,
        zone,
        "duplicate",
        std::slice::from_ref(&post_b),
        &["3fa91c07".to_owned()],
    );
    assert!(matches!(taken, Err(ZoneEditError::Taken(ref id)) if id == "3fa91c07"), "{taken:?}");

    // Two naming one collider: the first taken out leaves it, the second takes it, and the one no one names
    // now stays as it was.
    set.edit(zone)
        .expect("open")
        .set_ron("both name a", &path("placements[1].colliders[0]"), "\"post_a\"")
        .expect("lands");
    let names = |set: &DocumentSet| -> Vec<String> {
        let document = set.get::<ColliderDocument>(colliders_id).and_then(|document| document.value());
        document.expect("reads").colliders.iter().map(|entry| entry.name.clone()).collect()
    };
    sapphire_document::zone::remove(&mut set, zone, "delete", &[path(r#"placements["3fa91c07"]"#)])
        .expect("taken out");
    assert_eq!(names(&set), ["ground", "post_a", "post_b"], "the other still names post_a");
    sapphire_document::zone::remove(&mut set, zone, "delete", &[post_b]).expect("taken out");
    assert_eq!(names(&set), ["ground", "post_b"]);
    assert_eq!(set.zone_value(zone).placements.len(), 1);
    assert_eq!(set.undo(zone), Ok(Took::Step));
    assert_eq!(
        names(&set),
        ["ground", "post_a", "post_b"],
        "one undo puts the placement and its collider back"
    );
    assert_eq!(set.zone_value(zone).placements.len(), 2);
}

/// A placement turned takes the colliders it names round with it, about where it stands, turning each as far:
/// back as well as on, about -Y the other way, and its degrees kept in (-180, 180].
#[test]
fn a_placement_turned_turns_its_colliders() {
    let dir = TestDir::new("turned");
    let (mut set, zone, _) = zone_and_colliders(&dir);
    let id = sapphire_document::zone::colliders_of(&mut set, zone).expect("opens").expect("named");
    let edit = |set: &mut DocumentSet, at: &str, ron: &str| {
        set.edit(id).expect("open").set_ron("set up", &path(at), ron).expect("lands");
    };
    edit(&mut set, r#"colliders["post_b"].position[0]"#, "7.35");
    edit(&mut set, r#"colliders["post_a"].rotation"#, "AxisAngle(axis: (0.0, -1.0, 0.0), degrees: 10.0)");
    let turn = |set: &mut DocumentSet, index: usize, degrees: &str| {
        edit_with_colliders(set, zone, "turn a placement", |zone| {
            zone.set_spelled("turn a placement", &path(&format!("placements[{index}].turn")), degrees)
        })
        .expect("lands");
    };
    let entry = |set: &DocumentSet, name: &str| {
        let document = set.get::<ColliderDocument>(id).and_then(|document| document.value()).expect("reads");
        let entry = document.colliders.iter().find(|entry| entry.name == name).expect("named");
        (entry.position, entry.rotation)
    };
    let about_y = |degrees: f32| Rotation::AxisAngle { axis: [0.0, 1.0, 0.0], degrees };
    let by = |degrees: f32| det::quat_from_axis_angle(Vec3::Y, degrees.to_radians());
    let at = Vec3::new(6.35, 0.0, -6.0);

    // +30, then back 10: the collider a metre aside goes round about `at`, and is turned 20.
    turn(&mut set, 1, "30.0");
    turn(&mut set, 1, "20.0");
    let first = at + det::quat_rotate(by(30.0), Vec3::new(7.35, 2.0, -6.0) - at);
    let second = at + det::quat_rotate(by(-10.0), first - at);
    assert_eq!(entry(&set, "post_b"), (second.to_array(), about_y(20.0)));
    // On past 180: 20 and 170 is -170.
    turn(&mut set, 1, "190.0");
    assert_eq!(entry(&set, "post_b").1, about_y(-170.0));
    // A collider turned about -Y turns the other way: 10 about -Y and 30 about +Y is -20 about -Y.
    turn(&mut set, 0, "30.0");
    assert_eq!(
        entry(&set, "post_a"),
        ([-6.0, 2.0, -6.0], Rotation::AxisAngle { axis: [0.0, -1.0, 0.0], degrees: -20.0 })
    );
}

/// The same turn said another way, or a whole one, turns nothing: its colliders stay as they're written.
#[test]
fn a_placement_whose_turn_is_only_respelled_leaves_its_colliders() {
    let dir = TestDir::new("respelled");
    let (mut set, zone, _) = zone_and_colliders(&dir);
    let id = sapphire_document::zone::colliders_of(&mut set, zone).expect("opens").expect("named");
    let before = text(&set, id);
    for (field, ron) in [("rotation", "Some((0.0, 0.0, 0.0))"), ("rotation", "None"), ("turn", "360.0")] {
        let done = edit_with_colliders(&mut set, zone, "respell", |zone| {
            zone.set_ron("respell", &path(&format!("placements[1].{field}")), ron)
        });
        assert_eq!(done.expect("lands"), Outcome::Changed, "{ron}");
        assert_eq!(text(&set, id), before, "{ron}");
    }
}

trait ZoneValue {
    fn zone_value(&self, id: AssetId) -> &ZoneDocument;
}

impl ZoneValue for DocumentSet {
    fn zone_value(&self, id: AssetId) -> &ZoneDocument {
        self.get::<ZoneDocument>(id).and_then(|document| document.value()).expect("a zone that reads")
    }
}

/// The journal keeps what a set step left unsaved of each document it touched, and each comes back to the byte
/// with its undo walking back to its file. The set step itself isn't kept: each comes back with its own steps.
#[test]
fn the_journal_brings_back_each_document_a_set_step_touched() {
    let dir = TestDir::new("journal");
    let (set, moves, cue) = two_with_a_set_step(&dir);
    let journal_at = dir.0.join("journal");
    let mut journal = Journal::open(&journal_at).expect("a session");
    assert!(journal.write(&set).is_empty());
    // Stopped as a kill would stop it.
    drop(journal);

    let next = Journal::open(&journal_at).expect("the next session");
    assert_eq!(next.offers().len(), 2, "{:?}", next.unreadable());
    let mut again = dir.set();
    for (id, original) in [(moves, read(PLAYER)), (cue, read(CUE))] {
        let path = set.path(id).expect("open").to_owned();
        let entry = next.offer(&path).expect("offered by its path").entry.clone();
        let noticed = Kind::of(&path).expect("a kind").recover(&mut again, &entry).expect("taken");
        assert!(noticed.is_empty(), "{noticed:?}");
        assert_eq!(text(&again, id), text(&set, id), "byte for byte");
        let document = again.any_mut(id).expect("open");
        assert_eq!(document.undo_label(), Some("both"));
        while document.undo() {}
        assert_eq!(document.text(), original, "undo walks back to the file");
    }
    next.close().expect("closed");
}

#[test]
fn a_refused_bound_edit_leaves_the_outer_gestures_binding_alone() {
    let dir = TestDir::new("nested");
    let (mut set, zone, _) = zone_and_colliders(&dir);
    let moves = open(&mut set, &dir.write("a.moves.ron", &read(PLAYER)));
    let cue = open(&mut set, &dir.write("b.cue.ron", &read(CUE)));
    for bound in [false, true] {
        set.begin_gesture("outer");
        set.edit(moves).expect("open").set_ron("drag", &path("moves[0].startup"), "9").unwrap();
        set.edit(cue).expect("open").set_ron("drag", &path("volume_db[0]"), "-0.5").unwrap();
        let carry = |set: &mut DocumentSet, x: &str| {
            edit_with_colliders(set, zone, "move", |zone| {
                zone.set_spelled("move", &path("placements[1].at[0]"), x)
            })
            .expect("lands")
        };
        if bound {
            carry(&mut set, "7.0");
        }
        for _ in 0..2 {
            let _ = set.together("inner", |set| {
                carry(set, "8.0");
                Err::<(), _>("cancel")
            });
        }
        set.end_gesture();
        assert_eq!(set.set_step(cue, false).expect("joined").bound, bound);
        assert_eq!(set.undo(cue), Ok(Took::Step));
    }
}

#[test]
fn a_reused_path_never_redirects_a_collider_edit() {
    use sapphire_document::identity::{new_id, sidecar_path, sidecar_text};
    for present in [true, false] {
        let dir = TestDir::new("moved");
        let (mut set, zone, original) = zone_and_colliders(&dir);
        set.rescan().expect("indexed");
        let moved = dir.0.join("another.colliders.ron");
        if present {
            fs::copy(&original, &moved).expect("move source");
            fs::rename(sidecar_path(&original), sidecar_path(&moved)).expect("move sidecar");
        }
        let replacement = new_id().expect("id");
        fs::write(sidecar_path(&original), sidecar_text(replacement, None)).expect("another id");
        let edit = edit_with_colliders(&mut set, zone, "move", |zone| {
            zone.set_spelled("move", &path("placements[1].at[0]"), "7.0")
        });
        assert_eq!(edit.is_ok(), present);
        assert!(set.any(replacement).is_none());
        if present {
            assert_eq!(collider_at(&set, &moved, "post_b")[0], 7.0);
        } else {
            assert!(set.dirty().is_empty());
        }
    }
}

/// The layer contributes a third post to two zones, with shared or separate geometry.
#[test]
fn a_shared_layer_checks_and_carries_every_parent() {
    use sapphire_document::zone;
    for shared in [true, false] {
        let dir = TestDir::new("shared");
        let (mut set, first, colliders) = zone_and_colliders(&dir);
        let layer_path = dir.write("shared.zonelayer.ron", r#"(
            type: "sapphire::zone::ZoneLayer", version: 1,
            data: (placements: [
                (id: "gate", prefab: "1ff3290e-5fa9-4f61-b891-2ca6d76b285f", at: (0.0, 0.0, 0.0), colliders: ["post_a"]),
            ]),
        )"#);
        let a = open(&mut set, &colliders);
        let b = if shared {
            a
        } else {
            let geometry = text(&set, a);
            open(&mut set, &dir.write("other.colliders.ron", &geometry))
        };
        let parent = text(&set, first)
            .replace("grid: ", r#"layers: ["shared.zonelayer.ron"], grid: "#)
            .replace(r#", colliders: ["post_a"]"#, "");
        fs::write(set.path(first).unwrap(), &parent).expect("add layer");
        set.refresh();
        let second = parent.replace("3fa91c07", "second").replace(&a.to_string(), &b.to_string());
        open(&mut set, &dir.write("second.zone.ron", &second));
        let layer = open(&mut set, &layer_path);
        for taken in ["3fa91c07", "second"] {
            let result = edit_with_colliders(&mut set, layer, "rename", |doc| {
                doc.set_spelled("rename", &path(r#"placements["gate"].id"#), &format!("{taken:?}"))
            });
            assert!(matches!(result, Err(ZoneEditError::Taken(_))), "{result:?}");
        }
        let held = zone::hold(&mut set, layer).expect("snapshot");
        set.begin_gesture("move");
        for x in ["1.0", "2.0"] {
            zone::edit_with_colliders_from(&mut set, layer, "move", Some(&held), |doc| {
                doc.set_spelled("move", &path(r#"placements["gate"].at[0]"#), x)
            })
            .expect("move");
        }
        set.end_gesture();
        for id in [a, b] {
            assert_eq!(collider_at(&set, set.path(id).unwrap(), "post_a")[0], -4.0);
        }
        assert_eq!(set.undo(b), Ok(Took::Step));
        assert!(set.dirty().is_empty());

        let gate = [path(r#"placements["gate"]"#)];
        zone::duplicate(&mut set, layer, "copy", &gate, &["copy".to_owned()]).expect("duplicate");
        assert!(set.is_dirty(a) && set.is_dirty(b));
        assert_eq!(set.undo(a), Ok(Took::Step));
        zone::remove(&mut set, layer, "remove", &gate).expect("remove");
        assert!(set.is_dirty(a) && set.is_dirty(b));
        assert_eq!(set.undo(layer), Ok(Took::Step));

        fs::write(&layer_path, "()").expect("unreadable layer");
        set.refresh();
        let result = zone::remove(&mut set, first, "remove", &[path(r#"placements["8b2e5d40"]"#)]);
        assert!(result.unwrap_err().to_string().contains("shared.zonelayer.ron"));
        assert!(set.dirty().is_empty());
    }
}

#[test]
fn moving_an_open_file_keeps_its_set_gesture_intact() {
    let dir = TestDir::new("moving");
    let mut set = dir.set();
    let a = open(&mut set, &dir.write("a.cue.ron", &read(CUE)));
    let b = open(&mut set, &dir.write("b.cue.ron", &read(CUE)));
    set.begin_gesture("drag");
    let volume = path("volume_db[0]");
    for id in [a, b] {
        set.edit(id).expect("open").set_ron("drag", &volume, "-1.0").expect("edit");
    }
    let destination = dir.0.join("moved.cue.ron");
    set.move_to(a, &destination).expect("move");
    set.edit(a).expect("open").set_ron("drag", &volume, "-2.0").expect("edit again");
    assert!(set.cancel_gesture());
    assert_eq!(set.find(a), Some(destination));
    assert_eq!((text(&set, a), text(&set, b)), (read(CUE), read(CUE)));
}

#[test]
fn a_shared_collider_follows_identified_entries_once_through_a_reorder_and_decimal_drag() {
    use sapphire_document::{Document, zone};
    let dir = TestDir::new("shared_drag");
    let (mut set, id, colliders) = zone_and_colliders(&dir);
    let zone = set.edit(id).expect("open");
    zone.set_ron("share", &path("placements[1].colliders[0]"), "\"post_a\"").expect("claim");
    zone.set_ron("raise", &path("placements[1].at[1]"), "10.0").expect("raise");
    let held = zone::hold(&mut set, id).expect("held");
    let geometry = open(&mut set, &colliders);
    let original = text(&set, geometry);
    edit_with_colliders(&mut set, id, "swap", |zone| {
        zone.as_any_mut().downcast_mut::<Document<ZoneDocument>>().expect("zone").reorder(
            "swap",
            &path("placements"),
            0,
            1,
        )
    })
    .expect("swap");
    assert_eq!(text(&set, geometry), original);
    let raised = |set: &mut DocumentSet, upper| {
        zone::edit_with_colliders_from(set, id, "move", Some(&held), |zone| {
            zone.set_spelled("move", &path("placements[0].at[1]"), upper)?;
            zone.set_spelled("move", &path("placements[1].at[1]"), "0.1")
        })
    };
    assert!(matches!(raised(&mut set, "10.2"), Err(ZoneEditError::MovedApart(_))));
    assert_eq!(text(&set, geometry), original);
    raised(&mut set, "10.1").expect("same decimal offset");
    assert_eq!(collider_at(&set, &colliders, "post_a"), [-6.0, 2.1, -6.0]);
    assert_eq!(set.undo(id), Ok(Took::Step));
    assert_eq!(text(&set, geometry), original);
}

#[test]
fn a_missing_collider_does_not_bind_unrelated_edits() {
    let dir = TestDir::new("missing_collider");
    let (mut set, zone, _) = zone_and_colliders(&dir);
    let cue = open(&mut set, &dir.write("b.cue.ron", &read(CUE)));
    set.edit(zone)
        .expect("zone")
        .set_ron("missing", &path("placements[0].colliders[0]"), "\"gone\"")
        .expect("claim");
    set.begin_gesture("outer");
    set.edit(cue).expect("cue").set_ron("volume", &path("volume_db[0]"), "-0.5").expect("edit");
    edit_with_colliders(&mut set, zone, "move", |zone| {
        zone.set_spelled("move", &path("placements[0].at[1]"), "1.0")
    })
    .expect("move");
    set.end_gesture();
    assert!(!set.set_step(zone, false).expect("joined").bound);
}

#[test]
fn a_partial_undo_reports_even_the_open_member_it_did_not_undo() {
    let dir = TestDir::new("three_way");
    let mut set = dir.set();
    let [a, b, c] =
        ["a", "b", "c"].map(|name| open(&mut set, &dir.write(&format!("{name}.cue.ron"), &read(CUE))));
    set.begin_gesture("group");
    for id in [a, b, c] {
        set.edit(id).expect("open").set_ron("volume", &path("volume_db[0]"), "-0.5").expect("edit");
    }
    set.end_gesture();
    let retained = text(&set, b);
    set.close(c);
    let Took::Apart { mut left, .. } = set.undo(a).expect("undo") else { panic!("a partial undo") };
    left.sort();
    assert_eq!(left, [dir.0.join("b.cue.ron"), dir.0.join("c.cue.ron")]);
    assert_eq!(text(&set, b), retained);
    assert_eq!(text(&set, a), read(CUE));
}

#[test]
fn evicting_the_last_part_of_a_set_step_separates_future_saves() {
    let dir = TestDir::new("evict");
    let mut set = dir.set();
    let a = open(&mut set, &dir.write("a.moves.ron", &read(PLAYER)));
    let b = open(&mut set, &dir.write("b.moves.ron", &read(PLAYER)));
    let startup = path("moves[0].startup");
    set.begin_gesture("group");
    for id in [a, b] {
        set.edit(id).expect("open").set_ron("group", &startup, "9").expect("edit");
    }
    set.end_gesture();
    for id in [a, b] {
        assert_eq!(set.joined(a), [b]);
        let document = set.get_mut::<sapphire_moves::MoveSetDocument>(id).expect("moves");
        document.set_history_limit(0);
        document.set_text("individual", &startup, "8").expect("edit");
    }
    assert!(set.joined(a).is_empty());
    assert!(set.joined(b).is_empty());
}
