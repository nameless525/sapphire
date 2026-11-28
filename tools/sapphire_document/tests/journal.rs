//! The journal (M6 T3): a session's unsaved text kept after each step, offered to the next editor once the
//! session ends without closing, and taken back as the document it was, or as a conflict with a file that
//! moved on, through the rebase. Nothing here writes a source. A binary document's bytes (M6 T13a) are kept whole
//! beside its entry, and come back as they stood, or as a conflict settled whole.

mod support;

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use std::{env, fs, process};

use sapphire_assets::AssetId;
use sapphire_document::journal::{JOURNAL_VERSION, STALE_MAKING, Unsaved};
use sapphire_document::{
    DocumentSet, Journal, JournalEntry, Kind, Noticed, Outcome, SetError, kinds, registry_of,
};
use sapphire_moves::MoveSetDocument;
use support::{read, tile};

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

/// A document whose text hasn't changed is passed over by its revision however often the journal is asked, and
/// each change, a gesture's frames among them, is one write; a move to another path is one more.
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
    set.any_mut(id).expect("open").begin_gesture("drag");
    for _ in 0..10 {
        bump(&mut set, id, "active");
        assert!(journal.write(&set).is_empty());
        assert!(journal.write(&set).is_empty());
    }
    assert_eq!(journal.stats().writes, 11, "a write for each of the gesture's changes, and none between");
    set.any_mut(id).expect("open").end_gesture();
    assert!(journal.write(&set).is_empty());
    assert_eq!(journal.stats().writes, 11, "the gesture's end changes no text");
    set.move_to(id, &dir.0.join("b.moves.ron")).expect("moved");
    assert!(journal.write(&set).is_empty());
    assert_eq!(journal.stats().writes, 12, "its new path");
    let [(_, writes), _] = journal.stats().counters();
    assert_eq!(writes, 12);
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

    let later = entry.to_text().replacen("version: 2", "version: 4", 1);
    assert!(JournalEntry::parse(&later).expect_err("another version").contains("version 4"));
    let unknown = entry.to_text().replacen("text:", "by: \"me\",\n    text:", 1);
    assert!(JournalEntry::parse(&unknown).is_err());
    // A later entry, with a field this editor doesn't know: refused by its version, not by the field.
    let later = unknown.replacen("version: 2", "version: 4", 1);
    let why = JournalEntry::parse(&later).expect_err("another version");
    assert!(why.contains("an entry of version 4"), "{why}");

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
    third.version = JOURNAL_VERSION;
    assert_eq!(JournalEntry::parse(&third.to_text()), Ok(third.clone()));
    Kind::Moves.recover(&mut dir.set(), &third).expect("a text's version 3 entry comes back");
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
    assert_eq!(offer.entry.version, JOURNAL_VERSION);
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

/// A binary document's entry is held to itself: bytes without the hash it names, an entry of version 2 that says
/// it's binary, or one with a text, don't read or aren't taken. A saved document leaves neither file behind.
#[test]
fn a_binary_entry_is_held_to_its_hashes_and_a_save_leaves_nothing() {
    let dir = TestDir::new("binary_refused");
    let (path, mut set, id) = open_tile(&dir, "cell.testtile", 3);
    stamp(&mut set, id, 12);
    let entry = set.journal_entry(id).expect("dirty");
    assert_eq!(JournalEntry::parse(&entry.to_text()), Ok(entry.clone()));
    let old = entry.to_text().replacen(&format!("version: {JOURNAL_VERSION}"), "version: 2", 1);
    assert!(JournalEntry::parse(&old).expect_err("binary at 2").contains("only 3 has"));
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
