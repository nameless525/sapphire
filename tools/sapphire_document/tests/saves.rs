//! What a save and a change on disk promise of the one file behind a document, whatever's on either side: a
//! save is whole or refused, it never loses what it hasn't seen, and it leaves everything else where it was.
//! These came with the timeline editor (M2 T3), on a file type of its own. The set holds them now, and they
//! hold on the real player's moves, and on a binary document of the tests' own kind (M6 T13a).

mod support;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::{env, fs, process};

use sapphire_assets::AssetId;
use sapphire_document::disk::{Temporary, temporary_path};
use sapphire_document::{
    DocumentSet, Noticed, Outcome, SetError, WriteRefused, identity, kinds, registry_of,
};
use sapphire_moves::MoveSetDocument;
use support::{read, tile};

const REAL: [&str; 2] = ["content/combat/player/player.moves.ron", "content/combat/enemy/warrior.moves.ron"];
const NOT_TEXT: [u8; 3] = [0xff, 0xfe, 0x42];

fn player() -> String {
    read(REAL[0])
}

fn by_hand() -> String {
    let player = player();
    let changed = player.replacen("startup: 5", "startup: 8", 1);
    assert_ne!(changed, player);
    changed
}

struct TestDir(PathBuf);

impl TestDir {
    fn new(name: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = env::temp_dir().join(format!("sapphire_document_saves_{name}_{}_{unique}", process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("a temp dir");
        Self(dir)
    }

    fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, text).expect("a test file");
        path
    }

    /// What's there, but for the document and its sidecar.
    fn left_beside(&self) -> usize {
        fs::read_dir(&self.0).expect("lists").count() - 2
    }

    fn opened(&self, name: &str, text: &str) -> (PathBuf, DocumentSet, AssetId) {
        let path = self.write(name, text);
        let mut set = DocumentSet::new(vec![self.0.clone()]);
        let id = open(&mut set, &path).expect("opens");
        (path, set, id)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn open(set: &mut DocumentSet, path: &Path) -> Result<AssetId, SetError> {
    set.open(path, kinds::moves(), Arc::new(registry_of::<MoveSetDocument>()))
}

/// The first cue of the first move, at `at`.
fn move_a_cue(set: &mut DocumentSet, id: AssetId, at: u32) {
    let path = "moves[0].cues[0].at".parse().expect("a path");
    let document = set.get_mut::<MoveSetDocument>(id).expect("moves");
    assert_eq!(document.set_text("move a cue", &path, &at.to_string()), Ok(Outcome::Changed));
}

fn text(set: &DocumentSet, id: AssetId) -> String {
    set.any(id).expect("open").text().to_owned()
}

/// Open and save with no edit, and the file is what it was, on the real documents, comments and layout
/// included. An edit undone is no edit, whatever it did on the way.
#[test]
fn a_round_trip_with_no_edit_leaves_the_real_files_byte_identical() {
    for name in REAL {
        let source = read(name);
        let dir = TestDir::new("round_trip");
        let (path, mut set, id) = dir.opened("moves.ron", &source);
        assert!(!set.is_dirty(id), "{name}");
        set.save(id).expect("saves");
        assert_eq!(fs::read(&path).expect("reads"), source.as_bytes(), "{name}");
        move_a_cue(&mut set, id, 3);
        assert!(set.is_dirty(id), "{name}");
        assert!(set.any_mut(id).expect("open").undo());
        assert!(!set.is_dirty(id), "{name}");
        set.save(id).expect("saves");
        assert_eq!(fs::read(&path).expect("reads"), source.as_bytes(), "{name}");
        assert_eq!(dir.left_beside(), 0, "{name} left nothing beside it");
    }
}

/// A conflict settled by undoing the edits here is settled: the file's text is taken, and the next save has
/// nothing to refuse.
#[test]
fn undoing_back_to_the_file_settles_a_conflict() {
    let dir = TestDir::new("conflict_undone");
    let (path, mut set, id) = dir.opened("moves.ron", &player());
    move_a_cue(&mut set, id, 3);
    let elsewhere = player().replacen("name:", "name :", 1);
    fs::write(&path, &elsewhere).expect("someone else's save");
    set.refresh();
    assert!(set.conflict(id).is_some());
    assert!(set.any_mut(id).expect("open").undo());
    assert!(!set.is_dirty(id));
    set.refresh();
    assert_eq!(text(&set, id), elsewhere);
    assert!(set.conflict(id).is_none(), "nothing's in conflict");
    set.save(id).expect("nothing to refuse");
}

#[test]
fn a_save_writes_exactly_the_text_here() {
    let dir = TestDir::new("save");
    let (path, mut set, id) = dir.opened("moves.ron", &player());
    move_a_cue(&mut set, id, 3);
    set.save(id).expect("saves");
    assert!(!set.is_dirty(id));
    assert_eq!(fs::read_to_string(&path).expect("reads"), text(&set, id));
    assert_eq!(dir.left_beside(), 0);
}

/// The name every save used to write through: what's there isn't a save's to touch.
#[test]
fn a_save_leaves_a_file_at_an_old_temporary_name_alone() {
    let dir = TestDir::new("old_temporary");
    let there = dir.write(".moves.ron.sapphire_editor", "someone's");
    let (path, mut set, id) = dir.opened("moves.ron", &player());
    move_a_cue(&mut set, id, 3);
    set.save(id).expect("saves");
    assert_eq!(fs::read_to_string(&there).expect("still there"), "someone's");
    assert_eq!(fs::read_to_string(&path).expect("reads"), text(&set, id));
}

/// Nor does a link there lead a save to what it points at, or end up over the document.
#[cfg(unix)]
#[test]
fn a_save_doesnt_follow_a_link_at_an_old_temporary_name() {
    let dir = TestDir::new("old_temporary_link");
    let unrelated = dir.write("unrelated", "someone's");
    std::os::unix::fs::symlink(&unrelated, dir.0.join(".moves.ron.sapphire_editor")).expect("a link");
    let (path, mut set, id) = dir.opened("moves.ron", &player());
    move_a_cue(&mut set, id, 3);
    set.save(id).expect("saves");
    assert_eq!(fs::read_to_string(&unrelated).expect("reads"), "someone's");
    assert!(!fs::symlink_metadata(&path).expect("the document").is_symlink());
    assert_eq!(fs::read_to_string(&path).expect("reads"), text(&set, id));
}

/// A name a save would use, taken, is passed over: it writes through a file nothing else was at.
#[test]
fn a_save_passes_over_names_that_are_taken() {
    let dir = TestDir::new("taken_names");
    let (path, mut set, id) = dir.opened("moves.ron", &player());
    let first = temporary_path(&path, 0);
    fs::write(&first, "someone's").expect("a file there");
    #[cfg(unix)]
    let unrelated = {
        let unrelated = dir.write("unrelated", "someone's");
        std::os::unix::fs::symlink(&unrelated, temporary_path(&path, 1)).expect("a link there");
        unrelated
    };
    move_a_cue(&mut set, id, 3);
    set.save(id).expect("saves");
    assert_eq!(fs::read_to_string(&path).expect("reads"), text(&set, id));
    assert_eq!(fs::read_to_string(&first).expect("still there"), "someone's");
    #[cfg(unix)]
    {
        assert!(fs::symlink_metadata(temporary_path(&path, 1)).expect("a link").is_symlink());
        assert_eq!(fs::read_to_string(&unrelated).expect("reads"), "someone's");
    }
}

/// A save that can't finish takes away only what it made.
#[test]
fn a_failed_save_removes_only_its_own_temporary() {
    let dir = TestDir::new("failed");
    let path = dir.write("moves.ron", "the document");
    let there = temporary_path(&path, 0);
    fs::write(&there, "someone's").expect("a file there");
    let temporary = Temporary::beside(&path, "mine").expect("written");
    assert_eq!(temporary.path, temporary_path(&path, 1));
    assert_eq!(fs::read_to_string(&temporary.path).expect("reads"), "mine");
    drop(temporary);
    assert!(!temporary_path(&path, 1).exists());
    assert_eq!(fs::read_to_string(&there).expect("still there"), "someone's");
    assert_eq!(fs::read_to_string(&path).expect("reads"), "the document");
}

/// The file's mode goes with it.
#[cfg(unix)]
#[test]
fn a_save_keeps_the_files_mode() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = TestDir::new("mode");
    let (path, mut set, id) = dir.opened("moves.ron", &player());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).expect("a mode");
    move_a_cue(&mut set, id, 3);
    set.save(id).expect("saves");
    assert_eq!(fs::metadata(&path).expect("the file").permissions().mode() & 0o777, 0o640);
}

/// Editors saving one file at once: each is whole or refused, whoever reads it sees a whole file, and no
/// temporary is left, however the saves fall. Windows can fail a rename over a file someone's reading, which
/// is a save refused, not a broken file, and says nothing about this.
#[cfg(unix)]
#[test]
fn saves_racing_each_other_leave_a_whole_file() {
    const EDITORS: u32 = 4;
    const SAVES: u32 = 25;
    let dir = TestDir::new("racing");
    let source = player();
    let path = dir.write("moves.ron", &source);
    // The sidecar is the first opener's: the rest find it.
    open(&mut DocumentSet::new(vec![dir.0.clone()]), &path).expect("opens");
    let whole = |bytes: &[u8]| {
        let (head, tail) = (&source.as_bytes()[..200], &source.as_bytes()[source.len() - 200..]);
        bytes.starts_with(head) && bytes.ends_with(tail)
    };
    std::thread::scope(|scope| {
        let editors: Vec<_> = (0..EDITORS)
            .map(|editor| {
                let (path, root) = (&path, dir.0.clone());
                scope.spawn(move || {
                    let mut set = DocumentSet::new(vec![root]);
                    let id = open(&mut set, path).expect("opens");
                    for save in 0..SAVES {
                        move_a_cue(&mut set, id, (editor + 1) * 1000 + save);
                        match set.save(id) {
                            Ok(()) | Err(SetError::ChangedOnDisk { .. }) => {
                                set.keep_mine(id);
                            }
                            Err(error) => panic!("{error}"),
                        }
                    }
                })
            })
            .collect();
        while !editors.iter().all(std::thread::ScopedJoinHandle::is_finished) {
            let bytes = fs::read(&path).expect("always a file");
            assert!(whole(&bytes), "a save showed {} bytes of a file", bytes.len());
        }
        for editor in editors {
            editor.join().expect("an editor");
        }
    });
    assert!(whole(&fs::read(&path).expect("reads")));
    assert_eq!(dir.left_beside(), 0, "nothing beside it");
}

#[test]
fn a_change_on_disk_is_taken_if_nothing_would_be_lost() {
    let dir = TestDir::new("taken");
    let (path, mut set, id) = dir.opened("moves.ron", &player());
    set.refresh();
    assert_eq!(text(&set, id), player());

    fs::write(&path, by_hand()).expect("writes");
    set.refresh();
    assert_eq!(text(&set, id), by_hand());
    assert!(!set.is_dirty(id));
    assert_eq!(set.conflict(id), None);
    assert_eq!(set.any(id).expect("open").undo_label(), Some("the file changed on disk"));
}

#[test]
fn a_change_on_disk_over_edits_waits_and_a_save_wont_lose_either() {
    let dir = TestDir::new("conflict");
    let (path, mut set, id) = dir.opened("moves.ron", &player());
    move_a_cue(&mut set, id, 3);
    let mine = text(&set, id);

    fs::write(&path, by_hand()).expect("writes");
    set.refresh();
    assert_eq!(set.conflict(id), Some(by_hand().as_bytes()));
    assert_eq!(text(&set, id), mine);

    let refused = set.save(id).expect_err("would lose the hand edit");
    assert!(matches!(refused, SetError::ChangedOnDisk { .. }));
    assert_eq!(fs::read_to_string(&path).expect("reads"), by_hand());

    set.keep_mine(id);
    set.save(id).expect("saves");
    assert_eq!(fs::read_to_string(&path).expect("reads"), mine);

    fs::write(&path, by_hand()).expect("writes");
    move_a_cue(&mut set, id, 4);
    set.refresh();
    set.take_disk(id);
    assert_eq!(text(&set, id), by_hand());
    assert!(!set.is_dirty(id));
    assert_eq!(set.any(id).expect("open").undo_label(), Some("took the file's text from disk"));
}

/// Bytes that aren't text are still a change. A save won't write over what it couldn't read, unless it's told
/// to, and they can't be taken.
#[test]
fn a_save_wont_replace_a_file_that_stopped_being_text() {
    let dir = TestDir::new("not_text");
    let (path, mut set, id) = dir.opened("moves.ron", &player());
    move_a_cue(&mut set, id, 3);
    let mine = text(&set, id);
    fs::write(&path, NOT_TEXT).expect("someone else's save");

    set.refresh();
    let refused = set.save(id).expect_err("it would lose those bytes");
    assert!(matches!(refused, SetError::ChangedOnDisk { .. }), "{refused}");
    assert_eq!(fs::read(&path).expect("reads"), NOT_TEXT);
    assert_eq!(text(&set, id), mine);
    assert!(set.is_dirty(id));
    assert_eq!(dir.left_beside(), 0, "nothing left beside it");
    assert_eq!(set.conflict(id), Some(NOT_TEXT.as_slice()));

    assert!(!set.take_disk(id), "it can't be taken");
    assert_eq!(set.conflict(id), Some(NOT_TEXT.as_slice()));
    assert_eq!(text(&set, id), mine);
    assert!(set.save(id).is_err());
    set.keep_mine(id);
    set.refresh();
    assert_eq!(set.conflict(id), None, "looking in passing doesn't bring it back");
    set.save(id).expect("told to");
    assert_eq!(fs::read_to_string(&path).expect("reads"), mine);
    assert!(!set.is_dirty(id));
}

/// With nothing to write it's no save either, and it doesn't say it saved.
#[test]
fn a_save_with_no_edits_says_so_of_a_file_that_stopped_being_text() {
    let dir = TestDir::new("not_text_clean");
    let (path, mut set, id) = dir.opened("moves.ron", &player());
    fs::write(&path, NOT_TEXT).expect("someone else's save");
    let refused = set.save(id).expect_err("the text here isn't what's there");
    assert!(matches!(refused, SetError::ChangedOnDisk { .. }), "{refused}");
    assert_eq!(fs::read(&path).expect("reads"), NOT_TEXT);
    assert_eq!(text(&set, id), player());

    // Put right, the conflict goes by itself, and no edit stands in the way of a save.
    fs::write(&path, player()).expect("put right");
    set.refresh();
    assert_eq!(set.conflict(id), None);
    set.save(id).expect("nothing to refuse");
}

/// A directory in the file's place is no place to write, and a look in passing doesn't mind it.
#[test]
fn a_save_refuses_a_directory_in_the_files_place() {
    let dir = TestDir::new("directory");
    let (path, mut set, id) = dir.opened("moves.ron", &player());
    move_a_cue(&mut set, id, 3);
    fs::remove_file(&path).expect("removed");
    fs::create_dir(&path).expect("a directory");
    fs::write(path.join("inside"), "someone's").expect("a file in it");
    set.refresh();
    assert!(set.conflict(id).is_none());
    assert!(matches!(set.save(id), Err(SetError::Io { .. })));
    assert_eq!(fs::read_to_string(path.join("inside")).expect("reads"), "someone's");
    assert!(set.is_dirty(id));
}

/// A file that can't be read can't be checked, so it isn't replaced: renaming over it needs no leave from the
/// file itself.
#[cfg(unix)]
#[test]
fn a_save_refuses_a_file_it_cant_read() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = TestDir::new("unreadable");
    let (path, mut set, id) = dir.opened("moves.ron", &player());
    move_a_cue(&mut set, id, 3);
    fs::write(&path, by_hand()).expect("someone else's save");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).expect("a mode");
    if fs::read(&path).is_ok() {
        return; // Root reads anything, so there's nothing to test.
    }
    set.refresh();
    assert!(set.conflict(id).is_none());
    let refused = set.save(id);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).expect("a mode");
    assert!(matches!(refused, Err(SetError::Io { .. })), "{refused:?}");
    assert_eq!(fs::read_to_string(&path).expect("reads"), by_hand());
}

/// With no edits here too: a save that says it saved leaves a file there, whole, and the text here was the only
/// copy left.
#[test]
fn a_save_with_no_edits_puts_back_a_file_thats_gone() {
    let dir = TestDir::new("gone_clean");
    let (path, mut set, id) = dir.opened("moves.ron", &player());
    fs::remove_file(&path).expect("removed");
    assert!(!set.is_dirty(id), "looking at the text alone");
    set.save(id).expect("saves");
    assert_eq!(fs::read_to_string(&path).expect("put back"), player());
    assert!(!set.is_dirty(id));
    assert_eq!(dir.left_beside(), 0, "nothing beside it");
}

/// A file that's gone has nothing to lose, and edits here are the only copy left: a save puts it back. Looking
/// in passing loses nothing, since a rename may be about to bring it back.
#[test]
fn a_save_puts_back_a_file_thats_gone() {
    let dir = TestDir::new("gone");
    let (path, mut set, id) = dir.opened("moves.ron", &player());
    move_a_cue(&mut set, id, 3);
    let mine = text(&set, id);
    fs::remove_file(&path).expect("removed");
    set.refresh();
    assert_eq!(text(&set, id), mine);
    assert!(set.conflict(id).is_none());
    set.save(id).expect("saves");
    assert_eq!(fs::read_to_string(&path).expect("reads"), mine);
}

/// A link in the file's place is read through like any other change: what it leads to is what's on disk.
#[cfg(unix)]
#[test]
fn a_link_to_other_text_in_the_files_place_is_a_change() {
    let dir = TestDir::new("link_replaced");
    let other = dir.write("other", &by_hand());
    let (path, mut set, id) = dir.opened("moves.ron", &player());
    move_a_cue(&mut set, id, 3);
    fs::remove_file(&path).expect("removed");
    std::os::unix::fs::symlink(&other, &path).expect("a link");
    assert!(matches!(set.save(id), Err(SetError::ChangedOnDisk { .. })));
    assert_eq!(fs::read_to_string(&other).expect("reads"), by_hand());
    assert!(fs::symlink_metadata(&path).expect("the link").is_symlink());
}

/// A document that is a link stays one: a save writes where it leads, and the link and whatever else reads that
/// file see it.
#[cfg(unix)]
#[test]
fn a_save_writes_through_a_document_that_is_a_link() {
    let dir = TestDir::new("link_document");
    let other = dir.write("elsewhere", &player());
    let path = dir.0.join("moves.ron");
    std::os::unix::fs::symlink(&other, &path).expect("a link");
    let mut set = DocumentSet::new(vec![dir.0.clone()]);
    let id = open(&mut set, &path).expect("opens");
    move_a_cue(&mut set, id, 3);
    set.save(id).expect("saves");
    assert!(fs::symlink_metadata(&path).expect("the link").is_symlink(), "it's still a link");
    assert_eq!(fs::read_to_string(&other).expect("reads"), text(&set, id));
    assert!(!set.is_dirty(id));
}

/// A name as long as a file system takes leaves no room for a temporary's to hold it whole.
#[test]
fn a_document_with_a_long_name_opens_and_saves() {
    for letter in ["a", "庭"] {
        // Its sidecar's name is 255 bytes, or as near as the letter comes.
        let name = letter.repeat((250 - ".moves.ron".len()) / letter.len()) + ".moves.ron";
        let dir = TestDir::new("long_name");
        let (path, mut set, id) = dir.opened(&name, &player());
        move_a_cue(&mut set, id, 3);
        set.save(id).expect("saves");
        assert_eq!(fs::read_to_string(&path).expect("reads"), text(&set, id));
        assert_eq!(dir.left_beside(), 0);
    }
}

/// The file a link leads to is what's written again when it's gone, through a second link too.
#[cfg(unix)]
#[test]
fn a_save_through_a_link_to_a_gone_file_puts_the_file_back() {
    let dir = TestDir::new("save_link_gone");
    fs::create_dir(dir.0.join("real")).expect("a folder");
    let real = dir.write("real/there.ron", &player());
    std::os::unix::fs::symlink("there.ron", dir.0.join("real/again.ron")).expect("links");
    let path = dir.0.join("linked.moves.ron");
    std::os::unix::fs::symlink("real/again.ron", &path).expect("links");
    let mut set = DocumentSet::new(vec![dir.0.clone()]);
    let id = open(&mut set, &path).expect("opens");
    move_a_cue(&mut set, id, 3);
    fs::remove_file(&real).expect("gone");
    set.save(id).expect("saves");
    assert!(fs::symlink_metadata(&path).expect("there").is_symlink(), "the link stays");
    assert_eq!(fs::read_to_string(&real).expect("reads"), text(&set, id));
}

#[test]
fn a_file_that_isnt_text_is_refused_and_a_broken_one_opens_saying_why() {
    let dir = TestDir::new("refused");
    let path = dir.write("moves.ron", "");
    fs::write(&path, [0xff, 0xfe, 0x00]).expect("writes");
    let mut set = DocumentSet::new(vec![dir.0.clone()]);
    assert!(matches!(open(&mut set, &path), Err(SetError::NotText { .. })));
    fs::write(&path, "(not a document").expect("writes");
    let id = open(&mut set, &path).expect("opens");
    assert!(set.any(id).expect("open").failure_message().is_some());
}

#[test]
fn creating_a_file_never_writes_through_a_taken_staging_name() {
    use sapphire_document::disk::create_whole;
    let dir = TestDir::new("create_collision");
    let original = dir.write("original.ron", "keep these bytes");
    let destination = dir.0.join("new.ron");
    let collision = temporary_path(&destination, 0);
    fs::hard_link(&original, &collision).expect("a retained hard link");
    // Also cover the old PID/counter staging scheme (counter zero in an isolated regression run).
    let old_collision = destination.with_file_name(format!(".new.ron.{}-0.tmp", process::id()));
    fs::hard_link(&original, &old_collision).expect("a retained old staging link");
    assert!(create_whole(&destination, b"new complete bytes").expect("create"));
    assert_eq!(fs::read_to_string(&original).expect("original"), "keep these bytes");
    assert_eq!(fs::read_to_string(&collision).expect("collision"), "keep these bytes");
    assert_eq!(fs::read_to_string(&old_collision).expect("old collision"), "keep these bytes");
    assert_eq!(fs::read(&destination).expect("published"), b"new complete bytes");
    assert!(!create_whole(&destination, b"must not replace").expect("existing"));
    assert_eq!(fs::read(&destination).expect("unchanged"), b"new complete bytes");
    assert!(!temporary_path(&destination, 1).exists());
}

#[test]
fn moving_a_file_never_overwrites_an_existing_destination() {
    use sapphire_document::disk::move_whole;
    let dir = TestDir::new("move_no_replace");
    let source = dir.write("source.ron", "source");
    let destination = dir.write("destination.ron", "destination");
    assert!(!move_whole(&source, &destination).expect("existing"));
    assert_eq!(fs::read_to_string(&source).expect("source"), "source");
    assert_eq!(fs::read_to_string(&destination).expect("destination"), "destination");
    fs::remove_file(&destination).expect("free the name");
    assert!(move_whole(&source, &destination).expect("move"));
    assert!(!source.exists());
    assert_eq!(fs::read_to_string(&destination).expect("destination"), "source");
}

#[cfg(unix)]
#[test]
fn unsupported_symlink_moves_leave_the_link_and_its_target_alone() {
    use sapphire_document::disk::move_whole;
    let dir = TestDir::new("move_symlink");
    let target = dir.write("target.ron", "target");
    let source = dir.0.join("link.ron");
    let destination = dir.0.join("destination.ron");
    std::os::unix::fs::symlink(&target, &source).expect("link");
    assert_eq!(
        move_whole(&source, &destination).expect_err("unsupported").kind(),
        std::io::ErrorKind::Unsupported
    );
    assert!(fs::symlink_metadata(&source).expect("link").is_symlink());
    assert!(!destination.exists());
    assert_eq!(fs::read_to_string(target).expect("target"), "target");
}

#[test]
fn a_changed_sidecar_identity_refuses_to_publish_edited_source_bytes() {
    use sapphire_document::identity::{self, IdentityError};
    let dir = TestDir::new("changed_identity");
    let source = player();
    let (path, mut set, id) = dir.opened("moves.ron", &source);
    move_a_cue(&mut set, id, 3);
    let sidecar = identity::sidecar_path(&path);
    let replacement = AssetId::from_bytes([8; 16]);
    assert_ne!(replacement, id);
    let other = identity::sidecar_text(replacement, Some("MoveSet(())"));
    fs::write(&sidecar, &other).expect("external identity edit");
    assert!(
        matches!(set.save(id), Err(SetError::Identity(IdentityError::Changed { was, now, .. })) if was == id && now == replacement)
    );
    assert_eq!(fs::read_to_string(&path).expect("source"), source);
    assert_eq!(fs::read_to_string(&sidecar).expect("sidecar"), other);
    assert!(set.is_dirty(id));
    fs::write(&sidecar, identity::sidecar_text(id, Some("MoveSet(())"))).expect("restore");
    set.save(id).expect("save after recovery");
    assert_eq!(fs::read_to_string(&path).expect("source"), text(&set, id));
}

// Binary documents (M6 T13a) keep the same promises: a save writes exactly the bytes through a temporary of its
// own, a change on disk is taken whole or waits, bytes that aren't one of its kind are never taken or replaced, and
// a file and a sidecar that are gone come back with the ID they held.

/// A tile of the tests' own kind, opened.
fn opened_tile(dir: &TestDir, name: &str, seed: u64) -> (PathBuf, DocumentSet, AssetId) {
    let path = dir.0.join(name);
    fs::write(&path, tile::tile(17, seed)).expect("a tile");
    let mut set = DocumentSet::new(vec![dir.0.clone()]);
    let id = set.open_binary(&path, &tile::TILE).expect("a tile opens");
    (path, set, id)
}

#[test]
fn reopening_a_tile_refuses_a_different_binary_kind() {
    static OTHER: sapphire_document::BinaryKind =
        sapphire_document::BinaryKind { name: "another kind", ..tile::TILE };
    let dir = TestDir::new("binary_kind");
    let (path, mut set, id) = opened_tile(&dir, "cell.testtile", 1);
    assert!(matches!(set.open_binary(&path, &OTHER), Err(SetError::DoesNotRead { .. })));
    assert_eq!(set.open_binary(&path, &tile::TILE).expect("same kind"), id);
}

/// A brush's row of heights, raised: a step of its own.
fn raise(set: &mut DocumentSet, id: AssetId, row: usize) {
    let run = tile::row_run(17, 0, 2, row, 9);
    let document = set.binary_mut(id).expect("a tile");
    let raised: Vec<u8> = document.bytes()[run.clone()].iter().map(|byte| byte.wrapping_add(1)).collect();
    assert_eq!(document.write("raise", run.start, &raised), Ok(Outcome::Changed));
}

fn bytes(set: &DocumentSet, id: AssetId) -> Vec<u8> {
    set.binary(id).expect("a tile").bytes().to_vec()
}

#[test]
fn a_binary_save_writes_exactly_its_bytes_through_a_temporary_of_its_own() {
    let dir = TestDir::new("binary_save");
    let there = temporary_path(&dir.0.join("cell.testtile"), 0);
    fs::write(&there, "someone's").expect("a file at the first temporary's name");
    let (path, mut set, id) = opened_tile(&dir, "cell.testtile", 1);
    assert!(identity::sidecar_path(&path).exists(), "a sidecar, made on opening");
    let opened = bytes(&set, id);
    set.save(id).expect("nothing to save");
    assert_eq!(fs::read(&path).expect("reads"), opened, "no edit, no write");
    raise(&mut set, id, 3);
    assert!(set.is_dirty(id));
    assert_eq!(set.dirty(), [id], "the set's list of what's unsaved has it");
    set.save(id).expect("saves");
    assert!(!set.is_dirty(id));
    assert_eq!(fs::read(&path).expect("reads"), bytes(&set, id));
    assert_eq!(fs::read_to_string(&there).expect("still there"), "someone's");
    assert_eq!(dir.left_beside(), 1, "only the file that was there already");
    // Undone to the file's bytes is clean; past the save, it's dirty, and saves back.
    assert!(set.undo(id).expect("undone").moved());
    assert!(set.is_dirty(id));
    assert!(set.save_all().is_empty());
    assert_eq!(fs::read(&path).expect("reads"), opened);
    assert_eq!(set.stats().bytes, opened.len());
}

#[cfg(unix)]
#[test]
fn a_binary_save_keeps_the_files_mode() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = TestDir::new("binary_mode");
    let (path, mut set, id) = opened_tile(&dir, "cell.testtile", 2);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).expect("a mode");
    raise(&mut set, id, 1);
    set.save(id).expect("saves");
    assert_eq!(fs::metadata(&path).expect("the file").permissions().mode() & 0o777, 0o640);
}

#[test]
fn bytes_that_arent_one_of_its_kind_never_open_and_are_never_taken_or_replaced() {
    let dir = TestDir::new("binary_not_one");
    let garbage = dir.0.join("garbage.testtile");
    fs::write(&garbage, b"half a tile").expect("written");
    let mut set = DocumentSet::new(vec![dir.0.clone()]);
    let refused = set.open_binary(&garbage, &tile::TILE).expect_err("not a tile");
    assert!(matches!(refused, SetError::DoesNotRead { .. }), "{refused}");
    assert!(!identity::sidecar_path(&garbage).exists(), "no ID for what didn't open");
    fs::remove_file(&garbage).expect("removed");

    let (path, mut set, id) = opened_tile(&dir, "cell.testtile", 3);
    raise(&mut set, id, 2);
    let mine = bytes(&set, id);
    fs::write(&path, b"half a tile").expect("someone's write, under way");
    assert!(set.refresh().is_empty(), "looking in passing waits");
    let refused = set.save(id).expect_err("it would lose those bytes");
    assert!(matches!(refused, SetError::ChangedOnDisk { .. }), "{refused}");
    assert_eq!(fs::read(&path).expect("reads"), b"half a tile");
    assert!(!set.take_disk(id), "it can't be taken");
    assert_eq!(bytes(&set, id), mine);
    assert!(set.rebase(id).is_none());
    assert!(set.keep_mine(id));
    set.save(id).expect("told to");
    assert_eq!(fs::read(&path).expect("reads"), mine);
    assert!(!set.is_dirty(id));
}

#[test]
fn a_binary_change_on_disk_is_taken_whole_if_nothing_would_be_lost_and_waits_over_edits() {
    let dir = TestDir::new("binary_moved_on");
    let (path, mut set, id) = opened_tile(&dir, "cell.testtile", 4);
    let opened = bytes(&set, id);
    let theirs = tile::tile(17, 40);
    fs::write(&path, &theirs).expect("someone's save");
    assert_eq!(set.refresh(), [Noticed::Taken { id }]);
    assert_eq!(bytes(&set, id), theirs);
    assert!(!set.is_dirty(id));
    assert!(set.undo(id).expect("undone").moved(), "a take is a step undo can take back");
    assert_eq!(bytes(&set, id), opened);
    assert!(set.redo(id).expect("redone").moved());

    raise(&mut set, id, 5);
    let mine = bytes(&set, id);
    let later = tile::tile(17, 41);
    fs::write(&path, &later).expect("someone's save");
    assert_eq!(set.refresh(), [Noticed::Conflict { id }]);
    assert_eq!(set.conflict(id), Some(later.as_slice()));
    assert!(matches!(set.save(id), Err(SetError::ChangedOnDisk { .. })));
    assert_eq!(fs::read(&path).expect("reads"), later, "a save loses neither");
    assert_eq!(bytes(&set, id), mine);
    assert!(set.rebase(id).is_none(), "nothing is laid back by range");
    assert!(set.take_disk(id));
    assert_eq!(bytes(&set, id), later);
    assert!(!set.is_dirty(id));
    assert!(set.undo(id).expect("undone").moved());
    assert_eq!(bytes(&set, id), mine, "taking the file is a step undo takes back");
}

#[test]
fn a_binary_save_puts_back_a_gone_file_and_its_gone_sidecar_with_the_id_it_held() {
    let dir = TestDir::new("binary_gone");
    let (path, mut set, id) = opened_tile(&dir, "cell.testtile", 5);
    raise(&mut set, id, 6);
    fs::remove_file(&path).expect("removed");
    fs::remove_file(identity::sidecar_path(&path)).expect("removed");
    assert_eq!(set.refresh(), [Noticed::Gone { id }]);
    set.save(id).expect("saves");
    assert_eq!(fs::read(&path).expect("put back"), bytes(&set, id));
    assert_eq!(identity::read_id(&identity::sidecar_path(&path)).expect("its sidecar"), id);
    assert!(!set.is_dirty(id));
}

#[test]
fn a_header_write_is_refused_and_a_binary_document_is_no_text() {
    let dir = TestDir::new("binary_header");
    let (_, mut set, id) = opened_tile(&dir, "cell.testtile", 6);
    let opened = bytes(&set, id);
    let refused = set.binary_mut(id).expect("a tile").write("header", 4, &[9, 9]);
    assert!(matches!(refused, Err(WriteRefused::NotWritable { .. })), "{refused:?}");
    assert_eq!(bytes(&set, id), opened);
    assert!(!set.is_dirty(id));
    assert!(set.any(id).is_none() && set.edit(id).is_none(), "a text's half isn't there");
    assert!(set.file(id).expect("a file").as_text().is_none());
}

/// The look a timer makes often (M6 T12b) reads a file whole only once its length or modified time moved, or when
/// no look has read it yet; a write that moved neither (a coarse file system's times) waits for a whole look,
/// which reads every file whatever they say; and a file that goes is noticed as a whole look notices it.
#[test]
fn a_look_by_stamp_reads_only_what_moved() {
    let dir = TestDir::new("stamped");
    let (path, mut set, id) = dir.opened("moves.ron", &player());
    let reads = |set: &DocumentSet| set.stats().reads;
    assert_eq!(reads(&set), 0, "an open reads through its own way");
    assert!(set.refresh_moved().is_empty());
    assert_eq!(reads(&set), 1, "never read by a look: read once");
    for _ in 0..3 {
        assert!(set.refresh_moved().is_empty());
    }
    assert_eq!(reads(&set), 1, "nothing moved: nothing read");

    // The same length, and the modified time put back: only a whole look sees it.
    let modified = fs::metadata(&path).and_then(|metadata| metadata.modified()).expect("a modified time");
    let same_length = player().replacen("startup: 5", "startup: 6", 1);
    assert_eq!(same_length.len(), player().len());
    fs::write(&path, &same_length).expect("someone's save");
    fs::File::options()
        .write(true)
        .open(&path)
        .and_then(|file| file.set_times(fs::FileTimes::new().set_modified(modified)))
        .expect("the time put back");
    assert!(set.refresh_moved().is_empty());
    assert_eq!((reads(&set), text(&set, id)), (1, player()), "neither moved: not read");
    assert_eq!(set.refresh(), [Noticed::Taken { id }]);
    assert_eq!((reads(&set), text(&set, id)), (2, same_length.clone()), "a whole look reads it anyway");

    // The same length again, its modified time moved (the common case): read at the next look.
    let moved_on = player().replacen("startup: 5", "startup: 7", 1);
    assert_eq!(moved_on.len(), player().len());
    fs::write(&path, &moved_on).expect("someone's save");
    fs::File::options()
        .write(true)
        .open(&path)
        .and_then(|file| {
            file.set_times(fs::FileTimes::new().set_modified(modified + std::time::Duration::from_secs(2)))
        })
        .expect("the time moved on");
    assert_eq!(set.refresh_moved(), [Noticed::Taken { id }]);
    assert_eq!((reads(&set), text(&set, id)), (3, moved_on.clone()), "its time moved: read");

    // Another length, its time kept where it was: read, and taken.
    let longer = format!("{moved_on}// someone's note\n");
    fs::write(&path, &longer).expect("someone's save");
    fs::File::options()
        .write(true)
        .open(&path)
        .and_then(|file| {
            file.set_times(fs::FileTimes::new().set_modified(modified + std::time::Duration::from_secs(2)))
        })
        .expect("the time kept");
    assert_eq!(set.refresh_moved(), [Noticed::Taken { id }]);
    assert_eq!((reads(&set), text(&set, id)), (4, longer.clone()), "its length moved: read");
    assert!(set.refresh_moved().is_empty());
    assert_eq!(reads(&set), 4);

    // Gone, and said once; then put back as it was, its time too: read at the next look all the same.
    let was = fs::metadata(&path).and_then(|metadata| metadata.modified()).expect("a modified time");
    fs::remove_file(&path).expect("gone");
    assert_eq!(set.refresh_moved(), [Noticed::Gone { id }]);
    assert!(set.refresh_moved().is_empty());
    fs::write(&path, &longer).expect("put back");
    fs::File::options()
        .write(true)
        .open(&path)
        .and_then(|file| file.set_times(fs::FileTimes::new().set_modified(was)))
        .expect("its time put back");
    assert!(set.refresh_moved().is_empty());
    assert_eq!(reads(&set), 5, "a file that went is read when it's back, whatever its stamp");
}
