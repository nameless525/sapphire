//! The journal (M6 T3): a session's unsaved text kept after each step, offered to the next editor once the
//! session ends without closing, and taken back as the document it was, or as a conflict with a file that
//! moved on, through the rebase. Nothing here writes a source. A binary document's bytes (M6 T13a) are kept whole
//! beside its entry, and come back as they stood, or as a conflict settled whole.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use std::{env, fs, process};

use sapphire_assets::AssetId;
use sapphire_document::journal::{
    BINARY_JOURNAL_VERSION, CHANGES_BEFORE_WHOLE, JOURNAL_VERSION, JournalChange, STALE_MAKING,
    TEXT_JOURNAL_VERSION, Unsaved,
};
use sapphire_document::{
    Change, DocumentSet, HistoryStep, Journal, JournalEntry, Kind, Noticed, Outcome, SetError, kinds,
    registry_of,
};
use sapphire_moves::MoveSetDocument;

use crate::support::{self, read, tile};

const PLAYER: &str = "content/combat/player/player.moves.ron";

struct TestDir(PathBuf);

impl TestDir {
    fn new(name: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = env::temp_dir().join(format!("sapphire_journal_{name}_{}_{unique}", process::id()));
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

    fn journal(&self) -> Journal {
        Journal::open(&self.0.join("journal")).expect("a session")
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn open_moves(set: &mut DocumentSet, path: &Path) -> AssetId {
    set.open(path, kinds::moves(), Arc::new(registry_of::<MoveSetDocument>())).expect("opens")
}

/// Adds one to a number of the first move, as a step of its own or inside the gesture under way.
fn bump(set: &mut DocumentSet, id: AssetId, field: &str) {
    bump_move(set, id, 0, field);
}

/// Adds one to a number of a move.
fn bump_move(set: &mut DocumentSet, id: AssetId, mv: usize, field: &str) {
    let path = format!("moves[{mv}].{field}").parse().expect("a path");
    let document = set.get_mut::<MoveSetDocument>(id).expect("moves");
    let now = document.value().expect("reads").moves[mv].clone();
    let next = match field {
        "startup" => now.startup,
        "active" => now.active,
        _ => now.recovery,
    } + 1;
    assert_eq!(document.set_text(&format!("bump {field}"), &path, &next.to_string()), Ok(Outcome::Changed));
}

fn text(set: &DocumentSet, id: AssetId) -> String {
    set.any(id).expect("open").text().to_owned()
}

fn entries(journal: &Journal) -> usize {
    fs::read_dir(journal.session())
        .expect("its folder")
        .filter(|file| {
            file.as_ref().is_ok_and(|file| file.file_name().to_string_lossy().ends_with(".journal.ron"))
        })
        .count()
}

/// The text an ended session left, a gesture's middle in it, comes back byte for byte and as dirty, with its
/// steps for undo to walk back to the file. A session still running offers nothing.
#[test]
fn an_ended_session_offers_its_text_and_a_running_one_offers_nothing() {
    let dir = TestDir::new("offers");
    let path = dir.write("a.moves.ron", &read(PLAYER));
    let mut set = dir.set();
    let id = open_moves(&mut set, &path);
    bump(&mut set, id, "startup");
    set.any_mut(id).expect("open").begin_gesture("drag");
    bump(&mut set, id, "active");
    bump(&mut set, id, "active");
    let unsaved = text(&set, id);

    let mut first = dir.journal();
    assert!(first.write(&set).is_empty());
    assert!(first.write(&set).is_empty(), "nothing new, nothing written");
    assert_eq!(first.stats().writes, 1);
    assert_eq!(entries(&first), 1);

    let running = dir.journal();
    assert!(running.offers().is_empty(), "a session that's running isn't offered");
    drop(running);
    // Stopped as a kill would stop it: its folder stays, and its lock goes.
    drop(first);

    let mut next = dir.journal();
    assert_eq!(next.offers().len(), 1, "{:?}", next.unreadable());
    let entry = next.offer(&path).expect("offered by its path").entry.clone();
    assert_eq!(entry.text, unsaved);
    let mut again = dir.set();
    let noticed = Kind::Moves.recover(&mut again, &entry).expect("taken");
    assert!(noticed.is_empty(), "{noticed:?}");
    assert_eq!(text(&again, id), unsaved, "byte for byte");
    assert!(again.is_dirty(id));
    assert_eq!(again.conflict(id), None);
    assert_eq!(fs::read_to_string(&path).expect("the file"), read(PLAYER), "no source written");
    let document = again.any_mut(id).expect("open");
    assert_eq!(document.undo_label(), Some("drag"), "the gesture is a step");
    while document.undo() {}
    assert_eq!(document.text(), read(PLAYER), "undo walks back to the file");
    assert!(!document.is_dirty());

    assert!(next.forget(&path).expect("let go"));
    assert!(next.offers().is_empty());
    let sessions = fs::read_dir(dir.0.join("journal")).expect("the journal").count();
    assert_eq!(sessions, 1, "the ended sessions went with their last offers, and only this one's left");
    next.close().expect("closed");
    assert_eq!(fs::read_dir(dir.0.join("journal")).expect("the journal").count(), 0);
}

/// A file that moved on since its edits began comes back as a conflict, and the rebase lays the edits on top
/// of what's there. The file isn't written by any of it.
#[test]
fn a_file_that_moved_on_comes_back_as_a_conflict_and_the_edits_go_on_top() {
    let dir = TestDir::new("conflict");
    let path = dir.write("a.moves.ron", &read(PLAYER));
    let mut set = dir.set();
    let id = open_moves(&mut set, &path);
    bump(&mut set, id, "startup");
    let mut journal = dir.journal();
    assert!(journal.write(&set).is_empty());
    drop(journal);
    drop(set);

    // Someone else's save, of another move: an entry reached by its place guards all of itself.
    let mut theirs = dir.set();
    open_moves(&mut theirs, &path);
    bump_move(&mut theirs, id, 1, "recovery");
    theirs.save(id).expect("saved");
    let on_disk = fs::read_to_string(&path).expect("the file");

    let journal = dir.journal();
    let entry = journal.offer(&path).expect("offered").entry.clone();
    let mut set = dir.set();
    let noticed = Kind::Moves.recover(&mut set, &entry).expect("taken");
    assert_eq!(noticed, [Noticed::Conflict { id }]);
    assert_eq!(set.conflict(id), Some(on_disk.as_bytes()));
    assert_eq!(text(&set, id), entry.text, "the entry's text, until someone settles it");
    assert!(matches!(set.save(id), Err(SetError::ChangedOnDisk { .. })), "a save refuses");
    assert_eq!(fs::read_to_string(&path).expect("the file"), on_disk, "nothing written over it");

    let rebased = set.rebase(id).expect("a conflict to settle");
    assert_eq!((rebased.kept, rebased.refused.len(), rebased.beneath), (1, 0, false));
    let both = set.get::<MoveSetDocument>(id).expect("moves").value().expect("reads").moves.clone();
    let original = MoveSetDocument::parse(&read(PLAYER)).expect("reads").moves;
    assert_eq!(
        (both[0].startup, both[1].recovery),
        (original[0].startup + 1, original[1].recovery + 1),
        "the entry's and theirs"
    );
    assert_eq!(fs::read_to_string(&path).expect("the file"), on_disk, "still only a save writes");
}

/// After an undo past a save and a new edit, history can't say which edits weren't saved, so the entry keeps
/// the text they were made over, and it comes back as it was.
#[test]
fn history_that_cannot_say_keeps_what_its_edits_were_made_over() {
    let dir = TestDir::new("over");
    let path = dir.write("a.moves.ron", &read(PLAYER));
    let mut set = dir.set();
    let id = open_moves(&mut set, &path);
    bump(&mut set, id, "startup");
    set.save(id).expect("saved");
    let saved = fs::read_to_string(&path).expect("the file");
    assert!(set.any_mut(id).expect("open").undo());
    bump(&mut set, id, "active");
    let entry = set.journal_entry(id).expect("dirty");
    assert_eq!(entry.unsaved, Unsaved::Over(saved));
    let mut journal = dir.journal();
    assert!(journal.write(&set).is_empty());
    drop(journal);

    let journal = dir.journal();
    let mut again = dir.set();
    let taken = journal.offer(&path).expect("offered").entry.clone();
    assert_eq!(taken, entry);
    assert!(Kind::Moves.recover(&mut again, &taken).expect("taken").is_empty());
    assert_eq!(text(&again, id), entry.text);
    assert!(again.is_dirty(id));
}

/// The one entry this session holds, as its file reads, its last change laid on it.
fn the_entry(journal: &Journal) -> JournalEntry {
    JournalEntry::parse(&fs::read_to_string(the_entry_file(journal)).expect("an entry")).expect("it reads")
}

/// The file of the one entry this session holds.
fn the_entry_file(journal: &Journal) -> PathBuf {
    let mut files: Vec<PathBuf> = fs::read_dir(journal.session())
        .expect("its folder")
        .filter_map(|file| file.ok().map(|file| file.path()))
        .filter(|file| file.to_string_lossy().ends_with(".journal.ron"))
        .collect();
    assert_eq!(files.len(), 1, "{files:?}");
    files.remove(0)
}

/// A document whose text hasn't changed is passed over by its revision however often the journal is asked, and
/// each change is one write; a move to another path is one more. A gesture's frames (M6 T12f) are one whole write
/// at its first, then a change appended a frame, each the size of what the gesture changed, and one whole write at
/// its end: each frame's file reads as the text as it stands.
#[test]
fn an_unchanged_document_is_passed_over_and_each_change_is_one_write() {
    let dir = TestDir::new("revision");
    let path = dir.write("a.moves.ron", &read(PLAYER));
    let mut set = dir.set();
    let id = open_moves(&mut set, &path);
    bump(&mut set, id, "startup");
    let mut journal = dir.journal();
    for _ in 0..1000 {
        assert!(journal.write(&set).is_empty());
    }
    assert_eq!(journal.stats().writes, 1, "written once, passed over after");
    assert_eq!(the_entry(&journal).version, TEXT_JOURNAL_VERSION, "no gesture under way, so as before");
    set.any_mut(id).expect("open").begin_gesture("drag");
    let whole = journal.stats().bytes;
    for frame in 0..10 {
        bump(&mut set, id, "active");
        assert!(journal.write(&set).is_empty());
        assert!(journal.write(&set).is_empty());
        let entry = the_entry(&journal);
        assert_eq!((entry.version, &entry.text), (JOURNAL_VERSION, &text(&set, id)), "frame {frame}");
    }
    let stats = journal.stats();
    assert_eq!((stats.writes, stats.changes), (2, 9), "whole at the gesture's first frame, then its changes");
    // A change holds the gesture's step: its splice, a few bytes, and its record, whose guard is the move whole.
    let changes = stats.bytes - 2 * whole;
    assert!(
        changes < 9 * 2048 && changes < whole,
        "each the size of the gesture's: {changes} B, {whole} B whole"
    );
    set.any_mut(id).expect("open").end_gesture();
    assert!(journal.write(&set).is_empty());
    assert_eq!(journal.stats().writes, 3, "the gesture's end writes it whole, though it changes no text");
    let entry = the_entry(&journal);
    assert_eq!((entry.version, &entry.text), (TEXT_JOURNAL_VERSION, &text(&set, id)));
    assert!(journal.write(&set).is_empty());
    assert_eq!(journal.stats().writes, 3, "and once only");

    // A gesture of one frame writes once: its end has nothing appended to write whole.
    set.any_mut(id).expect("open").begin_gesture("nudge");
    bump(&mut set, id, "recovery");
    assert!(journal.write(&set).is_empty());
    set.any_mut(id).expect("open").end_gesture();
    assert!(journal.write(&set).is_empty());
    assert_eq!((journal.stats().writes, journal.stats().changes), (4, 9));
    set.move_to(id, &dir.0.join("b.moves.ron")).expect("moved");
    assert!(journal.write(&set).is_empty());
    assert_eq!(journal.stats().writes, 5, "its new path");
    let [(_, writes), (_, changes), _] = journal.stats().counters();
    assert_eq!((writes, changes), (5, 9));
}

/// Anything but the gesture moving since its entry was written whole writes it whole again: a gesture ended and
/// another begun between two frames, an undo of a step before the gesture, a save. So does each
/// [`CHANGES_BEFORE_WHOLE`]th change.
#[test]
fn a_gesture_appends_only_while_nothing_else_has_moved() {
    let dir = TestDir::new("appends");
    // A long comment, so that the changes up to the count come to fewer bytes than the entry whole, and one holding
    // what begins a change on a line of its own, which the entry's text writes as `\n`, so no change starts there.
    let padded = format!("/*\n#change 9 00\n*/\n// {}\n{}", "x".repeat(1 << 20), read(PLAYER));
    let path = dir.write("a.moves.ron", &padded);
    let mut set = dir.set();
    let id = open_moves(&mut set, &path);
    let mut journal = dir.journal();
    let frame = |set: &mut DocumentSet, journal: &mut Journal, field: &str| {
        bump(set, id, field);
        assert!(journal.write(set).is_empty());
        assert_eq!(the_entry(journal).text, text(set, id));
        let stats = journal.stats();
        (stats.writes, stats.changes)
    };
    set.any_mut(id).expect("open").begin_gesture("drag");
    assert_eq!(frame(&mut set, &mut journal, "active"), (1, 0));
    assert_eq!(frame(&mut set, &mut journal, "active"), (1, 1));
    // Ended and begun again between two frames: the first is a step of its own now.
    set.any_mut(id).expect("open").begin_gesture("drag again");
    assert_eq!(frame(&mut set, &mut journal, "startup"), (2, 1));
    assert_eq!(frame(&mut set, &mut journal, "startup"), (2, 2));
    // An undo of the gesture itself leaves the steps before it where they stood, so a new gesture's frames still go
    // on as changes: each is laid on what those steps left, whichever gesture it is.
    assert!(set.any_mut(id).expect("open").undo());
    set.any_mut(id).expect("open").begin_gesture("drag after the undo");
    assert_eq!(frame(&mut set, &mut journal, "recovery"), (2, 3));
    // An undo past it takes a step back from under the gesture: what's unsaved moved, so it's whole.
    assert!(set.any_mut(id).expect("open").undo());
    assert!(set.any_mut(id).expect("open").undo());
    set.any_mut(id).expect("open").begin_gesture("drag after two undos");
    assert_eq!(frame(&mut set, &mut journal, "recovery"), (3, 3));
    assert_eq!(frame(&mut set, &mut journal, "recovery"), (3, 4));

    // Up to the count, then whole again.
    for _ in 1..CHANGES_BEFORE_WHOLE {
        frame(&mut set, &mut journal, "recovery");
    }
    assert_eq!(journal.stats().changes, 3 + u64::from(CHANGES_BEFORE_WHOLE));
    assert_eq!(frame(&mut set, &mut journal, "recovery"), (4, 3 + u64::from(CHANGES_BEFORE_WHOLE)));
    set.save(id).expect("saved");
    assert!(journal.write(&set).is_empty());
    assert_eq!(entries(&journal), 0, "saved, so no entry");
}

/// A gesture of the first move and the last: its splice spans most of the text, so two changes of it hold more
/// than the entry's own bytes (which holds the gesture's step too), and at most one goes after each whole write.
#[test]
fn changes_never_come_to_more_bytes_than_the_entry_whole() {
    let dir = TestDir::new("both_ends");
    let path = dir.write("a.moves.ron", &read(PLAYER));
    let mut set = dir.set();
    let id = open_moves(&mut set, &path);
    let mut journal = dir.journal();
    let last = set.get::<MoveSetDocument>(id).expect("moves").value().expect("reads").moves.len() - 1;
    let (writes, changes) = (journal.stats().writes, journal.stats().changes);
    set.any_mut(id).expect("open").begin_gesture("both ends");
    for _ in 0..4 {
        bump_move(&mut set, id, 0, "startup");
        bump_move(&mut set, id, last, "startup");
        assert!(journal.write(&set).is_empty());
        assert_eq!(the_entry(&journal).text, text(&set, id));
    }
    let stats = journal.stats();
    let (writes, changes) = (stats.writes - writes, stats.changes - changes);
    assert!(writes >= 2 && changes <= writes, "{writes} whole, {changes} changes");
}

/// A kill mid-append leaves a change cut short at the file's end: it reads as none, and the entry comes back as
/// the change before it left it, its undo walking back to the file. The same with the cut anywhere in that last
/// change, its frame's header among them.
#[test]
fn a_kill_mid_append_recovers_the_changes_before_it() {
    let dir = TestDir::new("torn");
    let path = dir.write("a.moves.ron", &read(PLAYER));
    let mut set = dir.set();
    let id = open_moves(&mut set, &path);
    bump(&mut set, id, "startup");
    let mut journal = dir.journal();
    assert!(journal.write(&set).is_empty());
    set.any_mut(id).expect("open").begin_gesture("庭のサイズ");
    let mut texts = Vec::new();
    for _ in 0..4 {
        bump(&mut set, id, "active");
        assert!(journal.write(&set).is_empty());
        texts.push(text(&set, id));
    }
    assert_eq!((journal.stats().writes, journal.stats().changes), (2, 3));
    let file = the_entry_file(&journal);
    let whole = fs::read_to_string(&file).expect("the entry");
    let last = whole.rfind("\n#change ").expect("a change");
    drop(journal);
    drop(set);

    let character = whole[last..].find('庭').expect("multibyte label") + last;
    for end in [
        last + 1,
        whole.len() - 1,
        whole.len() - 9,
        whole.len() - 20,
        whole.len() - (whole.len() - last) / 2,
        character,
        character + 1,
        character + 2,
    ] {
        fs::write(&file, &whole.as_bytes()[..end]).expect("cut short");
        let journal = dir.journal();
        assert!(journal.unreadable().is_empty(), "{:?}", journal.unreadable());
        let entry = journal.offer(&path).expect("offered").entry.clone();
        assert_eq!(entry.text, texts[2], "cut at byte {end}: the change before the torn one");
        let mut again = dir.set();
        assert!(Kind::Moves.recover(&mut again, &entry).expect("taken").is_empty());
        assert_eq!(text(&again, id), texts[2]);
        let document = again.any_mut(id).expect("open");
        assert_eq!(document.undo_label(), Some("庭のサイズ"), "the gesture is a step");
        while document.undo() {}
        assert_eq!(document.text(), read(PLAYER), "undo walks back to the file");
        drop(journal);
    }
    // Whole, it's the last frame.
    fs::write(&file, &whole).expect("whole again");
    let journal = dir.journal();
    assert_eq!(journal.offer(&path).expect("offered").entry.text, texts[3]);
    drop(journal);
    // A change whose bytes have their hash but don't lay on the entry, which only a writer's fault leaves, is passed
    // over for the one before it, and named: one from a step the entry hasn't, one whose splice isn't in its text,
    // and one that doesn't read. With none before it that lays, the entry comes back as it was written whole.
    let unlaid = [
        ron::to_string(&JournalChange { from: 9, steps: Vec::new() }).expect("plain data"),
        ron::to_string(&JournalChange {
            from: 0,
            steps: vec![HistoryStep {
                label: "drag".to_owned(),
                change: Change { at: 0, removed: "not the text".to_owned(), inserted: String::new() },
                records: Vec::new(),
            }],
        })
        .expect("plain data"),
        "(from: 1, steps: [], by: \"someone\")".to_owned(),
    ];
    let first = whole.find("\n#change ").expect("a change");
    for (payload, why) in unlaid.iter().zip(["a change from step 9", "doesn't lay on its text", "by"]) {
        let hash = sapphire_document::journal::hash_of(payload.as_bytes());
        let bad = format!("\n#change {} {hash}\n{payload}", payload.len());
        for (kept, text, at) in [(&whole[..], &texts[3], 4), (&whole[..first], &texts[0], 1)] {
            fs::write(&file, format!("{kept}{bad}")).expect("written");
            let journal = dir.journal();
            assert_eq!(journal.offer(&path).expect("still offered").entry.text, *text, "{why}");
            let named = journal.unreadable();
            assert_eq!(named.len(), 1, "{named:?}");
            assert!(
                named[0].contains(&format!("its change {at} doesn't lay")) && named[0].contains(why),
                "{named:?}"
            );
        }
    }
}

/// An append that fails could leave a torn change that hides those after it, so the next write is whole: the poll's
/// retry with nothing new writes the entry whole again, the gesture's next frame appends to it, and what's offered
/// is the text as it stands.
#[test]
fn a_failed_append_is_tried_again_whole() {
    let dir = TestDir::new("failed_append");
    let path = dir.write("a.moves.ron", &read(PLAYER));
    let mut set = dir.set();
    let id = open_moves(&mut set, &path);
    let mut journal = dir.journal();
    set.any_mut(id).expect("open").begin_gesture("drag");
    bump(&mut set, id, "active");
    assert!(journal.write(&set).is_empty());
    let file = the_entry_file(&journal);
    fs::remove_file(&file).expect("taken away under it");
    bump(&mut set, id, "active");
    let failed = journal.write(&set);
    assert_eq!(failed.len(), 1, "the append has no file to go on");
    let stats = journal.stats();
    assert_eq!((stats.writes, stats.changes, stats.failed), (1, 0, 1));

    assert!(journal.write(&set).is_empty(), "tried again with nothing new");
    assert_eq!((journal.stats().writes, journal.stats().changes), (2, 0), "whole");
    assert_eq!(the_entry(&journal).text, text(&set, id));
    assert!(journal.write(&set).is_empty());
    assert_eq!(journal.stats().writes, 2, "and once");
    bump(&mut set, id, "active");
    assert!(journal.write(&set).is_empty());
    assert_eq!((journal.stats().writes, journal.stats().changes), (2, 1), "the next frame appends again");
    let unsaved = text(&set, id);
    drop(journal);
    drop(set);

    let journal = dir.journal();
    let entry = journal.offer(&path).expect("offered").entry.clone();
    assert_eq!(entry.text, unsaved);
    let mut again = dir.set();
    assert!(Kind::Moves.recover(&mut again, &entry).expect("taken").is_empty());
    let document = again.any_mut(id).expect("open");
    while document.undo() {}
    assert_eq!(document.text(), read(PLAYER), "undo walks back to the file");
}

/// Every version an editor wrote still reads, from bytes committed when version 4 came (M6 T12f): 1 (no hash of
/// its text), 2 (a text's, the hash), 3 (a text's, and a binary document's with its bytes beside it) and 4 (a
/// gesture's entry with changes after it, the last cut short as a kill mid-append leaves it). Each comes back over
/// the document it was written on, its undo walking back to it.
#[test]
fn every_older_version_reads_from_committed_bytes() {
    let fixtures = support::repository_root().join("tools/sapphire_document/test_content/journal");
    let base = fs::read_to_string(fixtures.join("chaser.moves.ron")).expect("the document");
    let original = MoveSetDocument::parse(&base).expect("reads").moves[0].clone();
    for (version, active) in [(1, 1), (2, 1), (3, 1), (4, 3)] {
        let dir = TestDir::new(&format!("version_{version}"));
        let path = dir.write("chaser.moves.ron", &base);
        let file = fixtures.join(format!("version_{version}.journal.ron"));
        let mut entry = JournalEntry::parse(&fs::read_to_string(&file).expect("committed"))
            .unwrap_or_else(|why| panic!("version {version}: {why}"));
        assert_eq!(entry.version, version);
        assert_eq!(entry.path, Path::new("chaser.moves.ron"));
        entry.path.clone_from(&path);
        let mut set = dir.set();
        Kind::Moves.recover(&mut set, &entry).unwrap_or_else(|why| panic!("version {version}: {why}"));
        let moves =
            set.get::<MoveSetDocument>(entry.id).expect("moves").value().expect("reads").moves.clone();
        assert_eq!(
            (moves[0].startup, moves[0].active),
            (original.startup + 1, original.active + active),
            "version {version}: a step and the gesture under way"
        );
        assert!(set.is_dirty(entry.id));
        let document = set.any_mut(entry.id).expect("open");
        assert_eq!(document.undo_label(), Some("drag"), "version {version}");
        while document.undo() {}
        assert_eq!(document.text(), base, "version {version}: undo walks back to the file");
    }

    let dir = TestDir::new("version_3_binary");
    let path = dir.0.join("cell.testtile");
    fs::write(&path, tile::tile(3, 1)).expect("a tile");
    let file = fixtures.join("version_3_binary.journal.ron");
    let mut entry = JournalEntry::parse(&fs::read_to_string(file).expect("committed")).expect("reads");
    assert_eq!((entry.version, entry.text.as_str()), (BINARY_JOURNAL_VERSION, ""));
    entry.path.clone_from(&path);
    let mut set = dir.set();
    set.recover_binary(&entry, tile::tile(3, 2), &tile::TILE).expect("taken");
    assert_eq!(set.binary(entry.id).expect("a tile").bytes(), tile::tile(3, 2));
    assert!(set.undo(entry.id).expect("undone").moved());
    assert_eq!(
        set.binary(entry.id).expect("a tile").bytes(),
        tile::tile(3, 1),
        "undo walks back to the file"
    );
}

/// `folder`, opened to set its times. Windows opens a directory only with backup semantics, and setting its
/// times needs the right to write its attributes.
fn open_folder(folder: &Path) -> std::io::Result<File> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_WRITE_ATTRIBUTES: u32 = 0x0100;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        File::options()
            .access_mode(FILE_WRITE_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(folder)
    }
    #[cfg(not(windows))]
    {
        File::open(folder)
    }
}

/// A session being made, its lock not yet in place, is neither offered nor taken away by an editor starting
/// then, whether its lock is held yet or not (made, and not yet locked: the race): its own editor is about to
/// hold it. One killed while it was made, untouched for a minute before the new session's start, goes; one
/// whose lock is still held stays however old.
#[test]
fn a_session_being_made_is_left_alone_and_one_killed_making_goes() {
    use std::fs::FileTimes;
    let dir = TestDir::new("making");
    let root = dir.0.join("journal");
    let session = |name: &str| {
        let folder = root.join(name);
        fs::create_dir_all(&folder).expect("its folder");
        let lock =
            File::create(folder.join(".session.lock.new")).expect("its lock, under the name it's made by");
        (folder, lock)
    };
    let age = |folder: &Path, lock: &File| {
        // Back from the file system's own time, as the sweep reads it.
        let now = lock.metadata().and_then(|meta| meta.modified()).expect("a time");
        let old = FileTimes::new().set_modified(now - STALE_MAKING - Duration::from_secs(5));
        lock.set_times(old).expect("aged");
        open_folder(folder).and_then(|folder| folder.set_times(old)).expect("aged");
    };
    let (fresh, _unheld) = session("making-0");
    let (held, held_lock) = session("making-1");
    held_lock.try_lock().expect("held, as by an editor between its lock and its rename");
    age(&held, &held_lock);
    let (killed, killed_lock) = session("making-2");
    age(&killed, &killed_lock);
    drop(killed_lock);
    let journal = dir.journal();
    assert!(journal.offers().is_empty() && journal.unreadable().is_empty());
    assert!(fresh.exists(), "made just now, not yet held: left for its own editor");
    assert!(held.exists(), "held: its editor runs");
    assert!(!killed.exists(), "killed while it was made: it holds nothing, and goes");
    assert!(journal.session().join("session.lock").exists(), "a session's lock is named once it's held");
    assert!(!journal.session().join(".session.lock.new").exists());
}

/// A document saved, or closed, takes its entry with it; a session that closes takes its folder.
#[test]
fn a_saved_document_leaves_no_entry_and_a_closed_session_no_folder() {
    let dir = TestDir::new("saved");
    let path = dir.write("a.moves.ron", &read(PLAYER));
    let other = dir.write("b.moves.ron", &read(PLAYER));
    let mut set = dir.set();
    let (a, b) = (open_moves(&mut set, &path), open_moves(&mut set, &other));
    bump(&mut set, a, "startup");
    bump(&mut set, b, "startup");
    let mut journal = dir.journal();
    assert!(journal.write(&set).is_empty());
    assert_eq!(entries(&journal), 2);
    set.save(a).expect("saved");
    set.close(b);
    assert!(journal.write(&set).is_empty());
    assert_eq!(entries(&journal), 0);
    assert_eq!(journal.stats().entries, 0);
    let session = journal.session().to_owned();
    journal.close().expect("closed");
    assert!(!session.exists());
    assert!(dir.journal().offers().is_empty(), "nothing's offered from a session that closed");
}

/// An entry that doesn't agree with itself is refused by name and changes nothing; one of another version, or
/// with a field it doesn't know, doesn't read.
#[test]
fn an_entry_that_does_not_agree_with_itself_is_refused() {
    let dir = TestDir::new("refused");
    let path = dir.write("a.moves.ron", &read(PLAYER));
    let mut set = dir.set();
    let id = open_moves(&mut set, &path);
    bump(&mut set, id, "startup");
    let entry = set.journal_entry(id).expect("dirty");
    assert_eq!(JournalEntry::parse(&entry.to_text()), Ok(entry.clone()));

    let mut wrong = entry.clone();
    wrong.disk = sapphire_document::journal::hash_of(b"something else");
    let mut again = dir.set();
    let refused = Kind::Moves.recover(&mut again, &wrong).expect_err("refused");
    assert!(matches!(refused, SetError::Journal { .. }), "{refused}");
    assert_eq!(again.stats().open, 0);

    let no_move = entry.to_text().replacen("version: 2", "version: 5", 1);
    assert!(JournalEntry::parse(&no_move).expect_err("no layer move").contains("layer moves"));
    let later = entry.to_text().replacen("version: 2", "version: 7", 1);
    assert!(JournalEntry::parse(&later).expect_err("another version").contains("version 7"));
    let unknown = entry.to_text().replacen("text:", "by: \"me\",\n    text:", 1);
    assert!(JournalEntry::parse(&unknown).is_err());
    // A later entry, with a field this editor doesn't know: refused by its version, not by the field.
    let later = unknown.replacen("version: 2", "version: 7", 1);
    let why = JournalEntry::parse(&later).expect_err("another version");
    assert!(why.contains("an entry of version 7"), "{why}");

    // Version 2 holds its text's hash: a text changed since doesn't read, and isn't taken back. A text's entry
    // stays at 2 beside binary documents' 3, so an editor from before them reads it.
    assert_eq!(entry.version, 2);
    let hash = entry.text_hash.clone().expect("a hash of its text");
    assert_eq!(hash, sapphire_document::journal::hash_of(entry.text.as_bytes()));
    let mut changed = entry.clone();
    changed.text = changed.text.replacen("startup", "start_up", 1);
    let why = JournalEntry::parse(&changed.to_text()).expect_err("its text changed");
    assert!(why.contains("doesn't have the hash"), "{why}");
    assert!(matches!(Kind::Moves.recover(&mut dir.set(), &changed), Err(SetError::Journal { .. })));
    let mut unhashed = entry.clone();
    unhashed.text_hash = None;
    assert!(JournalEntry::parse(&unhashed.to_text()).expect_err("no hash").contains("no hash"));
    // A text's entry that says 3 reads as one at 2 does, and comes back.
    let mut third = entry.clone();
    third.version = BINARY_JOURNAL_VERSION;
    assert_eq!(JournalEntry::parse(&third.to_text()), Ok(third.clone()));
    Kind::Moves.recover(&mut dir.set(), &third).expect("a text's version 3 entry comes back");
    // Changes require version 4 or later and steps. One at 4 with no changes reads.
    let change = ron::to_string(&JournalChange { from: 0, steps: Vec::new() }).expect("plain data");
    let hash = sapphire_document::journal::hash_of(change.as_bytes());
    let changed = format!("{}\n#change {} {hash}\n{change}", entry.to_text(), change.len());
    let why = JournalEntry::parse(&changed).expect_err("changes after a version 2 entry");
    assert!(why.contains("require version 4"), "{why}");
    let mut fourth = entry.clone();
    fourth.version = JOURNAL_VERSION;
    assert_eq!(JournalEntry::parse(&fourth.to_text()), Ok(fourth.clone()));
    let changed = format!("{}\n#change {} {hash}\n{change}", fourth.to_text(), change.len());
    let undone = JournalEntry::parse(&changed).expect("a change that takes the step back");
    assert_eq!((undone.text, undone.unsaved), (read(PLAYER), Unsaved::Steps(Vec::new())));
    let mut over = set.journal_entry(id).expect("dirty");
    (over.version, over.unsaved) = (JOURNAL_VERSION, Unsaved::Over(read(PLAYER)));
    assert!(JournalEntry::parse(&over.to_text()).expect_err("not a gesture's").contains("a gesture's"));
    // Version 1 had none, and still reads and comes back.
    let mut first = entry.clone();
    (first.version, first.text_hash) = (1, None);
    assert!(!first.to_text().contains("text_hash"), "{}", first.to_text());
    assert_eq!(JournalEntry::parse(&first.to_text()), Ok(first.clone()));
    let mut back = dir.set();
    Kind::Moves.recover(&mut back, &first).expect("a version 1 entry comes back");
    assert_eq!(back.stats().open, 1);

    // A document open with edits of its own isn't given up for an entry.
    let mut busy = dir.set();
    open_moves(&mut busy, &path);
    bump(&mut busy, id, "recovery");
    assert!(matches!(Kind::Moves.recover(&mut busy, &entry), Err(SetError::OpenWithEdits { .. })));
    assert_eq!(fs::read_to_string(&path).expect("the file"), read(PLAYER));
}

/// A tile of the tests' own binary kind (M6 T13a), opened.
fn open_tile(dir: &TestDir, name: &str, seed: u64) -> (PathBuf, DocumentSet, AssetId) {
    let path = dir.0.join(name);
    fs::write(&path, tile::tile(33, seed)).expect("a tile");
    let mut set = dir.set();
    let id = set.open_binary(&path, &tile::TILE).expect("a tile opens");
    (path, set, id)
}

/// A brush's disc of heights at row `y`, raised, inside the stroke under way.
fn stamp(set: &mut DocumentSet, id: AssetId, y: usize) {
    let document = set.binary_mut(id).expect("a tile");
    let writes: Vec<(usize, Vec<u8>)> = (y.saturating_sub(2)..y + 3)
        .map(|row| {
            let run = tile::row_run(33, 0, 10, row, 8);
            (run.start, document.bytes()[run].iter().map(|byte| byte.wrapping_add(3)).collect())
        })
        .collect();
    assert_eq!(document.write_all("brush", &writes), Ok(Outcome::Changed));
}

fn tile_bytes(set: &DocumentSet, id: AssetId) -> Vec<u8> {
    set.binary(id).expect("a tile").bytes().to_vec()
}

/// What's in a session's folder beside its entries: a binary document's bytes.
fn bytes_files(journal: &Journal) -> usize {
    fs::read_dir(journal.session())
        .expect("its folder")
        .filter(|file| {
            file.as_ref().is_ok_and(|file| file.file_name().to_string_lossy().ends_with(".journal.bytes"))
        })
        .count()
}

/// A stroke killed mid-way: its bytes as they stood come back byte for byte and dirty, with a step undo walks back
/// to the file in, and the file isn't written. The bytes the entry named before go when it names new ones.
#[test]
fn a_binary_stroke_killed_mid_way_is_offered_back_byte_for_byte() {
    let dir = TestDir::new("binary_offers");
    let (path, mut set, id) = open_tile(&dir, "cell.testtile", 1);
    let opened = tile_bytes(&set, id);
    let mut first = dir.journal();
    set.binary_mut(id).expect("a tile").begin_gesture("brush");
    stamp(&mut set, id, 4);
    assert!(first.write(&set).is_empty());
    stamp(&mut set, id, 5);
    stamp(&mut set, id, 5);
    assert!(first.write(&set).is_empty());
    assert!(first.write(&set).is_empty(), "nothing new, nothing written");
    assert_eq!(first.stats().writes, 2);
    assert_eq!((entries(&first), bytes_files(&first)), (1, 1), "the first bytes went with their entry");
    let unsaved = tile_bytes(&set, id);
    assert!(set.binary(id).expect("a tile").in_gesture(), "killed mid-stroke");
    // Stopped as a kill would stop it: its folder stays, and its lock goes.
    drop(first);
    drop(set);

    let mut next = dir.journal();
    assert_eq!(next.offers().len(), 1, "{:?}", next.unreadable());
    let offer = next.offer(&path).expect("offered by its path").clone();
    assert_eq!(offer.entry.version, BINARY_JOURNAL_VERSION);
    assert!(matches!(offer.entry.unsaved, Unsaved::Bytes(_)));
    let bytes = offer.bytes().expect("its bytes, beside it");
    assert_eq!(bytes, unsaved);
    let mut again = dir.set();
    assert!(matches!(Kind::Moves.recover(&mut again, &offer.entry), Err(SetError::Journal { .. })));
    let noticed = again.recover_binary(&offer.entry, bytes, &tile::TILE).expect("taken");
    assert!(noticed.is_empty(), "{noticed:?}");
    assert_eq!(tile_bytes(&again, id), unsaved, "byte for byte");
    assert!(again.is_dirty(id));
    assert_eq!(again.conflict(id), None);
    assert_eq!(fs::read(&path).expect("the file"), opened, "no source written");
    assert!(again.undo(id).expect("undone").moved());
    assert_eq!(tile_bytes(&again, id), opened, "undo walks back to the file");
    assert!(!again.is_dirty(id));

    assert!(next.forget(&path).expect("let go"));
    assert!(next.offers().is_empty());
    next.close().expect("closed");
    assert_eq!(fs::read_dir(dir.0.join("journal")).expect("the journal").count(), 0);
}

/// A file that moved on since a stroke began comes back as a conflict, settled whole: taking the file, which undo
/// takes back to the entry's bytes, or keeping those.
#[test]
fn a_binary_file_that_moved_on_comes_back_as_a_conflict_settled_whole() {
    let dir = TestDir::new("binary_moved_on");
    let (path, mut set, id) = open_tile(&dir, "cell.testtile", 2);
    stamp(&mut set, id, 8);
    let unsaved = tile_bytes(&set, id);
    let mut first = dir.journal();
    assert!(first.write(&set).is_empty());
    drop(first);
    let theirs = tile::tile(33, 20);
    fs::write(&path, &theirs).expect("someone's save");

    let next = dir.journal();
    let offer = next.offer(&path).expect("offered").clone();
    for keep in [false, true] {
        let mut again = dir.set();
        let noticed = again
            .recover_binary(&offer.entry, offer.bytes().expect("its bytes"), &tile::TILE)
            .expect("taken");
        assert_eq!(noticed, [Noticed::Conflict { id }]);
        assert_eq!(tile_bytes(&again, id), unsaved);
        assert!(again.rebase(id).is_none(), "nothing is laid back by range");
        assert!(matches!(again.save(id), Err(SetError::ChangedOnDisk { .. })));
        if keep {
            assert!(again.keep_mine(id));
            again.save(id).expect("told to");
            assert_eq!(fs::read(&path).expect("the file"), unsaved);
        } else {
            assert!(again.take_disk(id));
            assert_eq!(tile_bytes(&again, id), theirs);
            assert!(!again.is_dirty(id));
            assert!(again.undo(id).expect("undone").moved());
            assert_eq!(tile_bytes(&again, id), unsaved);
            assert_eq!(fs::read(&path).expect("the file"), theirs, "no source written");
        }
    }
}

/// A file emptied since a stroke began isn't what it began on, though an unknown beginning holds no bytes either: it
/// comes back as a conflict that a look keeps, and a save writes nothing until a person keeps the stroke's bytes.
#[test]
fn a_binary_file_emptied_since_comes_back_as_a_conflict() {
    let dir = TestDir::new("binary_emptied");
    let (path, mut set, id) = open_tile(&dir, "cell.testtile", 3);
    stamp(&mut set, id, 8);
    let unsaved = tile_bytes(&set, id);
    let mut first = dir.journal();
    assert!(first.write(&set).is_empty());
    drop(first);
    fs::write(&path, b"").expect("emptied");

    let next = dir.journal();
    let offer = next.offer(&path).expect("offered").clone();
    let mut again = dir.set();
    let noticed =
        again.recover_binary(&offer.entry, offer.bytes().expect("its bytes"), &tile::TILE).expect("taken");
    assert_eq!(noticed, [Noticed::Conflict { id }]);
    assert!(again.refresh().is_empty());
    assert!(again.conflict(id).is_some(), "a look keeps it");
    assert!(matches!(again.save(id), Err(SetError::ChangedOnDisk { .. })));
    assert_eq!(fs::read(&path).expect("the file"), b"", "nothing written");
    assert!(again.keep_mine(id));
    again.save(id).expect("told to");
    assert_eq!(fs::read(&path).expect("the file"), unsaved);
    assert!(!again.is_dirty(id));
}

/// A document taken back over a file emptied since, whose beginning is unknown, is journaled as having an unknown
/// beginning still: after a second crash, the emptied file is a conflict again, and a save is refused, where an
/// entry naming the empty bytes it held meanwhile read as a known, empty beginning, and a save overwrote the file.
/// `recover` takes each crash's offer back; the first session's entry goes once the second's journal holds it.
fn a_second_crash_keeps_it_unknown(
    dir: &TestDir,
    path: &Path,
    id: AssetId,
    recover: impl Fn(&mut DocumentSet, &Journal) -> Vec<Noticed>,
) {
    fs::write(path, b"").expect("emptied");
    let mut second = dir.journal();
    let mut again = dir.set();
    assert_eq!(recover(&mut again, &second), [Noticed::Conflict { id }], "the first crash's");
    assert!(second.write(&again).is_empty());
    assert!(second.forget(path).expect("let go"));
    // Stopped as a kill would stop it, a second time.
    drop(second);
    drop(again);

    let third = dir.journal();
    let mut last = dir.set();
    assert_eq!(recover(&mut last, &third), [Noticed::Conflict { id }], "the second crash's");
    assert!(matches!(last.save(id), Err(SetError::ChangedOnDisk { .. })));
    assert_eq!(fs::read(path).expect("the file"), b"", "nothing written");
}

#[test]
fn a_binary_beginning_unknown_stays_unknown_after_a_second_crash() {
    let dir = TestDir::new("binary_second_crash");
    let (path, mut set, id) = open_tile(&dir, "cell.testtile", 4);
    stamp(&mut set, id, 8);
    let mut first = dir.journal();
    assert!(first.write(&set).is_empty());
    drop(first);
    drop(set);
    a_second_crash_keeps_it_unknown(&dir, &path, id, |set, journal| {
        let offer = journal.offer(&path).expect("offered");
        set.recover_binary(&offer.entry, offer.bytes().expect("its bytes"), &tile::TILE).expect("taken")
    });
}

#[test]
fn a_text_beginning_unknown_stays_unknown_after_a_second_crash() {
    let dir = TestDir::new("text_second_crash");
    let path = dir.write("player.moves.ron", &read(PLAYER));
    let mut set = dir.set();
    let id = open_moves(&mut set, &path);
    bump(&mut set, id, "startup");
    // Kept over bytes that aren't text, so the entry holds its beginning only as a lossy text.
    fs::write(&path, [0xff, 0xfe, b'\n']).expect("rewritten as bytes");
    assert!(matches!(set.save(id), Err(SetError::ChangedOnDisk { .. })), "a save finds it");
    assert!(set.keep_mine(id));
    bump(&mut set, id, "active");
    let mut first = dir.journal();
    assert!(first.write(&set).is_empty());
    drop(first);
    drop(set);
    a_second_crash_keeps_it_unknown(&dir, &path, id, |set, journal| {
        Kind::Moves.recover(set, &journal.offer(&path).expect("offered").entry).expect("taken")
    });
}

/// A binary document's entry is held to itself: bytes without the hash it names, an entry of version 2 that says
/// it's binary, or one with a text, don't read or aren't taken. A saved document leaves neither file behind.
#[test]
fn a_binary_entry_is_held_to_its_hashes_and_a_save_leaves_nothing() {
    let dir = TestDir::new("binary_refused");
    let (path, mut set, id) = open_tile(&dir, "cell.testtile", 3);
    stamp(&mut set, id, 12);
    let entry = set.journal_entry(id).expect("dirty");
    assert_eq!(JournalEntry::parse(&entry.to_text()), Ok(entry.clone()));
    let old = entry.to_text().replacen(&format!("version: {BINARY_JOURNAL_VERSION}"), "version: 2", 1);
    assert!(JournalEntry::parse(&old).expect_err("binary at 2").contains("only 3 has"));
    let later = entry.to_text().replacen(&format!("version: {BINARY_JOURNAL_VERSION}"), "version: 4", 1);
    assert!(JournalEntry::parse(&later).is_err(), "a binary document's entry is never a gesture's at 4");
    let mut with_text = entry.clone();
    with_text.text = "text".to_owned();
    with_text.text_hash = Some(sapphire_document::journal::hash_of(b"text"));
    assert!(JournalEntry::parse(&with_text.to_text()).is_err());
    let wrong = tile::tile(33, 30);
    let refused = dir.set().recover_binary(&entry, wrong, &tile::TILE).expect_err("not its bytes");
    assert!(matches!(refused, SetError::Journal { .. }), "{refused}");
    let mut elsewhere = entry.clone();
    elsewhere.path.set_extension("ramp");
    let bytes = tile_bytes(&set, id);
    let refused = dir.set().recover_binary(&elsewhere, bytes, &tile::TILE).expect_err("not a tile's name");
    assert!(refused.to_string().contains("isn't a"), "{refused}");

    let mut journal = dir.journal();
    assert!(journal.write(&set).is_empty());
    let beside = journal.session().join(entry.bytes_file_name().expect("a binary document's"));
    fs::write(&beside, b"tampered").expect("written");
    drop(journal);
    let next = dir.journal();
    let why = next.offer(&path).expect("offered").bytes().expect_err("not the bytes it names");
    assert!(why.contains("hash"), "{why}");
    drop(next);

    let mut journal = dir.journal();
    assert!(journal.write(&set).is_empty());
    assert_eq!((entries(&journal), bytes_files(&journal)), (1, 1));
    set.save(id).expect("saved");
    assert!(journal.write(&set).is_empty());
    assert_eq!((entries(&journal), bytes_files(&journal)), (0, 0));
}

#[test]
fn a_failed_binary_transfer_retries_just_the_chosen_offer() {
    let dir = TestDir::new("choose_tile");
    let (path, mut set, id) = open_tile(&dir, "cell.testtile", 1);
    for y in [4, 7, 10] {
        stamp(&mut set, id, y);
        assert!(dir.journal().write(&set).is_empty());
    }
    let mut next = dir.journal();
    let offers = next.offers().to_vec();
    assert_eq!(offers.len(), 3);
    assert!(next.offer(&path).is_none());
    next.forget(&path).expect_err("ambiguous");
    assert!(next.forget_offer(&offers[2].key).expect("drop the last"));
    let mut again = dir.set();
    let chosen = &offers[1];
    let bytes = chosen.bytes().expect("the middle");
    let first = offers[0].bytes().expect("the first");
    again.recover_binary(&chosen.entry, bytes.clone(), &tile::TILE).expect("take the middle");
    next.took(chosen);
    let file = next.session().join(format!("{id}.journal.ron"));
    fs::create_dir(&file).expect("block descriptor after writing the bytes");
    assert_eq!(next.write(&again).len(), 1);
    assert_eq!(next.offers(), &offers[..2]);
    assert_eq!(chosen.bytes().expect("still there"), bytes);
    fs::remove_dir(file).expect("unblock");
    assert!(next.write(&again).is_empty());
    assert_eq!(next.offers(), &offers[..1]);
    next.close_script(&again).expect("release recoveries");
    let reopened = dir.journal();
    assert_eq!(reopened.offers().len(), 2);
    for expected in [first, bytes] {
        assert!(reopened.offers().iter().any(|offer| offer.bytes().expect("payload") == expected));
    }
}

#[test]
fn a_fresh_history_never_appends_to_an_old_copy_at_the_same_path() {
    for (comment, flush) in [("new", false), ("longer", false), ("new", true)] {
        let dir = TestDir::new("fresh_history");
        let base = read(PLAYER);
        let path = dir.write("a.moves.ron", &format!("{base}\n// old"));
        let mut set = dir.set();
        let id = open_moves(&mut set, &path);
        let mut journal = dir.journal();
        set.any_mut(id).expect("open").begin_gesture("first");
        bump(&mut set, id, "startup");
        assert!(journal.write(&set).is_empty());
        set.any_mut(id).expect("open").cancel_gesture();
        assert!(set.close(id));
        if flush {
            assert!(journal.write(&set).is_empty());
        }
        let changed = format!("{base}\n// {comment}");
        fs::write(&path, &changed).expect("external edit");
        assert_eq!(open_moves(&mut set, &path), id);
        set.any_mut(id).expect("open").begin_gesture("second");
        for _ in 0..2 {
            bump(&mut set, id, "startup");
            assert!(journal.write(&set).is_empty());
        }
        assert_eq!((journal.stats().writes, journal.stats().changes), (2, 1));
        drop(journal);
        let journal = dir.journal();
        let entry = &journal.offer(&path).expect("offered").entry;
        assert_eq!(entry.text, text(&set, id));
        assert_eq!(entry.base().expect("undo"), changed);
    }
}

/// Stand a directory in for a file, so unlink fails even with permission to write the session.
fn fail_cleanup(journal: &mut Journal, set: &DocumentSet, file: &Path) {
    let aside = file.with_extension("aside");
    fs::rename(file, &aside).expect("set aside");
    fs::create_dir(file).expect("block removal");
    let failed = journal.stats().failed;
    for attempt in 1..=2 {
        assert_eq!(journal.write(set).len(), 1);
        assert_eq!(journal.stats().failed, failed + attempt);
    }
    fs::remove_dir(file).expect("unblock");
    fs::rename(aside, file).expect("restore");
}

#[test]
fn a_failed_removal_retries_until_removed_or_superseded() {
    for action in ["undo", "save", "close", "edit"] {
        let dir = TestDir::new("retry");
        let path = dir.write("a.moves.ron", &read(PLAYER));
        let mut set = dir.set();
        let id = open_moves(&mut set, &path);
        let mut journal = dir.journal();
        bump(&mut set, id, "startup");
        assert!(journal.write(&set).is_empty());
        let file = the_entry_file(&journal);
        match action {
            "close" => assert!(set.close(id)),
            "save" => set.save(id).expect("saved"),
            _ => assert!(set.undo(id).expect("undo").moved()),
        }
        fail_cleanup(&mut journal, &set, &file);
        if action == "edit" {
            bump(&mut set, id, "active");
        }
        assert!(journal.write(&set).is_empty());
        assert!(journal.write(&set).is_empty());
        drop(journal);
        let next = dir.journal();
        if action == "edit" {
            assert_eq!(next.offer(&path).expect("new offer").entry.text, text(&set, id));
        } else {
            assert!(next.offers().is_empty(), "{action}");
        }
    }
}

#[test]
fn a_binary_payload_waits_for_its_descriptor_and_survives_reuse() {
    for reuse in [false, true] {
        let dir = TestDir::new("retry_tile");
        let (path, mut set, id) = open_tile(&dir, "tile.testtile", 1);
        stamp(&mut set, id, 5);
        let mut journal = dir.journal();
        assert!(journal.write(&set).is_empty());
        let file = the_entry_file(&journal);
        let bytes = journal.session().join(the_entry(&journal).bytes_file_name().expect("payload"));
        assert!(set.undo(id).expect("undo").moved());
        fail_cleanup(&mut journal, &set, &file);
        assert!(bytes.is_file(), "the descriptor still needs its payload");
        fail_cleanup(&mut journal, &set, &bytes);
        assert!(!file.exists());
        if reuse {
            assert!(set.redo(id).expect("redo").moved());
        }
        assert!(journal.write(&set).is_empty());
        assert!(journal.write(&set).is_empty());
        assert_eq!(bytes.exists(), reuse);
        drop(journal);
        let next = dir.journal();
        if reuse {
            assert_eq!(next.offer(&path).expect("offer").bytes().expect("payload"), tile_bytes(&set, id));
        } else {
            assert!(next.offers().is_empty());
        }
    }
}

#[test]
fn an_offer_cannot_remove_a_replacement_at_the_same_name() {
    let dir = TestDir::new("stale_offer");
    let (path, mut set, id) = open_tile(&dir, "tile.testtile", 1);
    stamp(&mut set, id, 5);
    let mut first = dir.journal();
    assert!(first.write(&set).is_empty());
    let file = the_entry_file(&first);
    let payload = first.session().join(the_entry(&first).bytes_file_name().expect("payload"));
    drop(first);
    let mut next = dir.journal();
    let key = next.offer(&path).expect("offer").key.clone();
    for changed in [&file, &payload] {
        let original = fs::read(changed).expect("original");
        fs::write(changed, "different").expect("replace");
        next.forget_offer(&key).expect_err("the selection is stale");
        assert_eq!(fs::read(changed).expect("preserved"), b"different");
        fs::write(changed, original).expect("restore");
    }
    assert!(next.forget_offer(&key).expect("same offer"));
    assert!(!file.exists() && !payload.exists());
}

#[test]
fn an_offer_whose_bytes_were_damaged_when_it_was_listed_can_be_let_go() {
    let dir = TestDir::new("damaged_offer");
    let (path, mut set, id) = open_tile(&dir, "tile.testtile", 1);
    stamp(&mut set, id, 5);
    let mut first = dir.journal();
    assert!(first.write(&set).is_empty());
    let file = the_entry_file(&first);
    let payload = first.session().join(the_entry(&first).bytes_file_name().expect("payload"));
    drop(first);
    fs::write(&payload, "cut short").expect("damaged");
    let mut next = dir.journal();
    let offer = next.offer(&path).expect("offer").clone();
    offer.bytes().expect_err("it can't be recovered");
    fs::write(&payload, "different").expect("replaced since");
    next.forget_offer(&offer.key).expect_err("those aren't the bytes offered");
    fs::write(&payload, "cut short").expect("as listed");
    assert!(next.forget_offer(&offer.key).expect("let go"));
    assert!(!file.exists() && !payload.exists());
    drop(next);
    assert!(dir.journal().offers().is_empty(), "it isn't offered again");
}

#[test]
fn an_offer_whose_file_or_bytes_are_gone_can_still_be_let_go() {
    for (gone, taken) in [("entry", false), ("entry", true), ("bytes", false)] {
        let dir = TestDir::new("gone_offer");
        let (path, mut set, id) = open_tile(&dir, "tile.testtile", 1);
        stamp(&mut set, id, 5);
        let mut first = dir.journal();
        assert!(first.write(&set).is_empty());
        let file = the_entry_file(&first);
        let bytes = first.session().join(the_entry(&first).bytes_file_name().expect("payload"));
        drop(first);
        let mut next = dir.journal();
        let offer = next.offer(&path).expect("offer").clone();
        fs::remove_file(if gone == "entry" { &file } else { &bytes }).expect("gone by hand");
        if taken {
            next.took(&offer);
            assert!(next.write(&set).is_empty(), "nothing is left to take away");
        } else {
            assert!(next.forget_offer(&offer.key).expect(gone));
        }
        assert!(next.offers().is_empty(), "{gone}");
        assert!(!file.exists() && !bytes.exists(), "{gone}");
    }
}
