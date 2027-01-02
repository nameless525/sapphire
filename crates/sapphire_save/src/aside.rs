//! Keeping a damaged file, or settings that a launch hasn't read, rather than overwriting them, so a player or
//! a bug report can still have what they held.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use crate::LOG_TARGET;

/// How many damaged copies of one file stay on disk, the newest. A file that keeps going bad must
/// not fill a phone.
pub const KEPT_ASIDE: usize = 8;

/// How many stay of the settings that a launch wrote over and hadn't read when it started, the newest.
pub const KEPT_UNREAD: usize = 3;

/// What a file is kept aside for. Each has names and numbers of its own, so that neither pushes out the other's.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Aside {
    /// It's damaged: `<file>.bad.<n>`.
    Damaged,
    /// Settings that the launch writing over them couldn't read when it started, or that weren't there then:
    /// `<file>.unread.<n>`.
    Unread,
}

impl Aside {
    const fn name(self) -> &'static str {
        match self {
            Self::Damaged => "bad",
            Self::Unread => "unread",
        }
    }

    const fn kept(self) -> usize {
        match self {
            Self::Damaged => KEPT_ASIDE,
            Self::Unread => KEPT_UNREAD,
        }
    }
}

/// Copies `file` to its next name as an `aside`, numbered past any earlier copy, and logs it. It's a copy so
/// that a process dying right after leaves the file where the next load sees it again,
/// never no file at all. The copy is on the disk before this returns, since the caller replaces the
/// file next, and a file whose newest copy already holds the same bytes isn't copied again: a full disk
/// can fail its replacement time after time. A failure is logged and returned as `None`: a player
/// can't be stuck on a file that can't even be copied.
pub(crate) fn keep_aside(file: &Path, aside: Aside, why: &str) -> Option<PathBuf> {
    match copy_aside(file, aside) {
        Ok(copy) => {
            tracing::warn!(
                target: LOG_TARGET,
                file = %file.display(),
                aside = %copy.display(),
                why,
                "kept a file aside"
            );
            Some(copy)
        }
        Err(error) => {
            tracing::error!(
                target: LOG_TARGET,
                file = %file.display(),
                %error,
                why,
                "couldn't keep a file aside; it will be replaced"
            );
            None
        }
    }
}

/// Puts `new`, by `replace`, in the place of `file`, settings that can't be read, and keeps those as an
/// [`Aside::Unread`]. They can't be copied, so their next name is a hard link, which asks nothing of what they hold,
/// and `replace` then takes only the old name from them: at every moment the old file or the new one is there.
///
/// Where there can be no link, as on a volume without them or for a folder, `file` is renamed instead. Then there's no
/// file until the new one is there, and a process that dies between leaves the old one under its new name alone.
///
/// If it can't be renamed either, nothing is written. If `replace` fails and the new file isn't there, the old one
/// stays or goes back, under its old name alone, and no older copy has gone for it.
pub(crate) fn replace_unreadable(
    file: &Path,
    why: &io::Error,
    new: &[u8],
    replace: impl FnOnce(&Path, &[u8]) -> io::Result<()>,
) -> io::Result<()> {
    let kept = Asides::of(file, Aside::Unread).and_then(|asides| {
        let aside = asides.next()?;
        let linked = fs::hard_link(file, &aside).is_ok();
        if !linked {
            fs::rename(file, &aside)?;
        }
        Ok((asides, aside, linked))
    });
    let (asides, aside, linked) = kept.map_err(|error| {
        io::Error::new(error.kind(), format!("the file there can't be read ({why}) or kept aside ({error})"))
    })?;
    let written = replace(file, new);
    let replaced = is_there(&written, file, new);
    let undone = !replaced
        && if linked {
            // The write can have failed after its rename with the new file unreadable too, and then the link is the
            // old one's only name.
            is_same(file, &aside) && fs::remove_file(&aside).is_ok()
        } else {
            matches!(fs::exists(file), Ok(false)) && fs::rename(&aside, file).is_ok()
        };
    if !undone {
        tracing::warn!(
            target: LOG_TARGET,
            file = %file.display(),
            aside = %aside.display(),
            %why,
            "kept a file that can't be read aside"
        );
    }
    if replaced {
        asides.prune();
    }
    written
}

/// Whether a write left `new` at `file`. It can fail and still have: its last step flushes the directory.
pub(crate) fn is_there(written: &io::Result<()>, file: &Path, new: &[u8]) -> bool {
    written.is_ok() || fs::read(file).is_ok_and(|there| there == new)
}

/// Whether both are names of one file. In doubt they aren't.
fn is_same(a: &Path, b: &Path) -> bool {
    let id = |path| fs::symlink_metadata(path).and_then(|data| file_id(&data));
    matches!((id(a), id(b)), (Ok(a), Ok(b)) if a == b)
}

/// What a file has to itself: its volume and its number there.
#[cfg(unix)]
fn file_id(data: &fs::Metadata) -> io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt as _;

    Ok((data.dev(), data.ino()))
}

/// Its length and its time: std's file number for Windows isn't stable yet, and NTFS counts time in steps of 100 ns.
#[cfg(not(unix))]
fn file_id(data: &fs::Metadata) -> io::Result<(u64, std::time::SystemTime)> {
    Ok((data.len(), data.modified()?))
}

fn copy_aside(file: &Path, aside: Aside) -> io::Result<PathBuf> {
    let asides = Asides::of(file, aside)?;
    let aside = asides.next()?;
    let bytes = fs::read(file)?;
    if let Some(newest) = asides.numbers.last().map(|newest| asides.path(*newest))
        && fs::read(&newest).is_ok_and(|kept| kept == bytes)
    {
        return Ok(newest);
    }
    if let Err(error) = write_new(&aside, &bytes) {
        // Cut short, it would hold nothing worth a place among the kept.
        let _ = fs::remove_file(&aside);
        return Err(error);
    }
    asides.prune();
    Ok(aside)
}

/// What of a file is kept aside already for one reason, by number, the oldest first.
struct Asides<'a> {
    dir: &'a Path,
    aside: Aside,
    prefix: String,
    numbers: Vec<u64>,
}

impl<'a> Asides<'a> {
    fn of(file: &'a Path, aside: Aside) -> io::Result<Self> {
        let dir = file.parent().ok_or_else(|| io::Error::other("the file has no directory"))?;
        let name = file.file_name().and_then(OsStr::to_str).ok_or_else(|| io::Error::other("not UTF-8"))?;
        let prefix = format!("{name}.{}.", aside.name());
        let mut numbers: Vec<u64> = fs::read_dir(dir)?
            .filter_map(Result::ok)
            .filter_map(|entry| entry.file_name().to_str()?.strip_prefix(&prefix)?.parse().ok())
            .collect();
        numbers.sort_unstable();
        Ok(Self { dir, aside, prefix, numbers })
    }

    fn path(&self, number: u64) -> PathBuf {
        self.dir.join(format!("{}{number}", self.prefix))
    }

    /// Where the next one goes.
    fn next(&self) -> io::Result<PathBuf> {
        self.numbers
            .last()
            .map_or(Some(1), |last| last.checked_add(1))
            .map(|number| self.path(number))
            .ok_or_else(|| io::Error::other("the numbers for copies are exhausted"))
    }

    /// Removes the oldest, now that there's a new one: it and the newest of these make up the kept.
    fn prune(&self) {
        let oldest_kept = (self.numbers.len() + 1).saturating_sub(self.aside.kept());
        for old in &self.numbers[..oldest_kept] {
            let path = self.path(*old);
            if let Err(error) = fs::remove_file(&path) {
                tracing::warn!(target: LOG_TARGET, file = %path.display(), %error, "couldn't remove an old aside");
            }
        }
    }
}

fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::create(path)?;
    file.write_all(bytes)?;
    flush(&file)
}

/// Flushes `file` to its disk, as far as its volume can: macOS's full flush is refused on some network volumes, which
/// may send the file only at a plain one, so that's where a full server says so.
fn flush(file: &File) -> io::Result<()> {
    flush_with(file.sync_all(), || plain_flush(file))
}

/// `full`, a full flush's result, or `plain`'s where the volume refused it.
fn flush_with(full: io::Result<()>, plain: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    let Err(error) = &full else { return full };
    // `ENOTTY` and macOS's `ENOTSUP`, which have no kind of their own.
    let unknown_call = cfg!(unix) && matches!(error.raw_os_error(), Some(25 | 45));
    let unsupported = matches!(error.kind(), io::ErrorKind::InvalidInput | io::ErrorKind::Unsupported);
    if unknown_call || unsupported { plain() } else { full }
}

/// `fsync`, which [`File::sync_all`] isn't on macOS and iOS.
#[cfg(any(target_os = "macos", target_os = "ios"))]
fn plain_flush(file: &File) -> io::Result<()> {
    use std::os::fd::AsRawFd as _;

    // SAFETY: the descriptor is the open file `file` holds through the call.
    if unsafe { libc::fsync(file.as_raw_fd()) } == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// Nothing more to ask for: [`File::sync_all`] is the plain flush.
#[cfg(not(any(target_os = "macos", target_os = "ios")))]
fn plain_flush(_file: &File) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use sapphire_platform::durable_replace;

    use super::*;
    use crate::test_support::{Fault, Step, TestDir, died, faulty_replace};

    /// `/dev` refuses the full flush on macOS, as some network volumes do.
    #[cfg(unix)]
    #[test]
    fn a_volume_that_cannot_flush_is_no_failure() {
        flush(&File::open("/dev").unwrap()).unwrap();
    }

    /// A network volume can refuse the full flush and send the file only at the plain one, whose failure stands.
    #[test]
    fn a_plain_flush_that_failed_is_a_failure() {
        let refused = Err(io::ErrorKind::Unsupported.into());
        let error = flush_with(refused, || Err(io::ErrorKind::StorageFull.into())).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::StorageFull);
    }

    /// A replacement that fails again and again finds the same damage each time, which mustn't push out copies
    /// of other damage.
    #[test]
    fn the_same_damage_is_copied_once() {
        let dir = TestDir::new("aside_same");
        let file = dir.path().join("settings.ron");
        fs::write(&file, "first").expect("write");
        let first = keep_aside(&file, Aside::Damaged, "test").expect("keep");
        fs::write(&file, "second").expect("write");
        for _ in 0..=KEPT_ASIDE {
            assert_eq!(
                keep_aside(&file, Aside::Damaged, "test"),
                Some(dir.path().join("settings.ron.bad.2"))
            );
        }
        assert_eq!(fs::read_to_string(first).expect("the first damage is kept"), "first");
    }

    #[test]
    fn copies_are_numbered_and_only_the_newest_stay() {
        let dir = TestDir::new("aside");
        let file = dir.path().join("settings.ron");
        for round in 1..=KEPT_ASIDE + 3 {
            fs::write(&file, round.to_string()).expect("write");
            let aside = keep_aside(&file, Aside::Damaged, "test").expect("keep");
            assert_eq!(aside, dir.path().join(format!("settings.ron.bad.{round}")));
            assert_eq!(fs::read_to_string(&file).expect("the original stays"), round.to_string());
        }
        let mut kept: Vec<String> = fs::read_dir(dir.path())
            .expect("list")
            .map(|entry| entry.expect("entry").file_name().into_string().expect("UTF-8"))
            .filter(|name| name.contains(".bad."))
            .collect();
        kept.sort_by_key(|name| name.rsplit('.').next().and_then(|n| n.parse::<u32>().ok()));
        assert_eq!(kept.len(), KEPT_ASIDE);
        assert_eq!(kept.first().map(String::as_str), Some("settings.ron.bad.4"));
        assert_eq!(fs::read_to_string(dir.path().join(&kept[KEPT_ASIDE - 1])).expect("read"), "11");
    }

    #[test]
    fn another_file_with_a_similar_name_is_left_alone() {
        let dir = TestDir::new("aside_similar");
        let file = dir.path().join("a.ron");
        fs::write(&file, "x").expect("write");
        fs::write(dir.path().join("a.ron.bad.notes"), "y").expect("write");
        fs::write(dir.path().join("aa.ron.bad.9"), "z").expect("write");
        assert_eq!(keep_aside(&file, Aside::Damaged, "test"), Some(dir.path().join("a.ron.bad.1")));
    }

    /// Each of these has the newest few of its own, whatever there is of the other.
    #[test]
    fn a_damaged_file_and_an_unread_one_push_out_none_of_each_other() {
        let dir = TestDir::new("aside_kinds");
        let file = dir.path().join("settings.ron");
        for round in 1..=KEPT_ASIDE + 2 {
            fs::write(&file, format!("{round}")).expect("write");
            let damaged = keep_aside(&file, Aside::Damaged, "test").expect("kept");
            let unread = keep_aside(&file, Aside::Unread, "test").expect("kept");
            assert_eq!(damaged, dir.path().join(format!("settings.ron.bad.{round}")));
            assert_eq!(unread, dir.path().join(format!("settings.ron.unread.{round}")));
        }
        let count = |kind: &str| dir.listing().iter().filter(|name| name.contains(kind)).count();
        assert_eq!((count(".bad."), count(".unread.")), (KEPT_ASIDE, KEPT_UNREAD));
        assert_eq!(fs::read_to_string(dir.path().join("settings.ron.unread.10")).expect("the newest"), "10");
    }

    /// A file that can't be read is known by its name alone, so one that can stands in for it.
    fn unreadable(dir: &TestDir) -> (PathBuf, io::Error) {
        let file = dir.path().join("settings.ron");
        fs::write(&file, "old").expect("write");
        (file, io::Error::other("held"))
    }

    fn newest(dir: &TestDir) -> Option<String> {
        let mut asides = dir.listing().into_iter().filter(|name| name.contains(".unread."));
        asides.next_back().map(|name| fs::read_to_string(dir.path().join(name)).expect("read"))
    }

    #[test]
    fn an_unreadable_file_makes_room_for_the_new_one_and_keeps_its_bytes() {
        let dir = TestDir::new("aside_unreadable");
        let (file, why) = unreadable(&dir);
        for round in 1..=KEPT_UNREAD + 1 {
            fs::write(&file, format!("old {round}")).expect("write");
            replace_unreadable(&file, &why, b"new", durable_replace).expect("replaced");
            assert_eq!(fs::read_to_string(&file).expect("read"), "new");
            assert_eq!(newest(&dir), Some(format!("old {round}")));
        }
        assert_eq!(dir.listing().len(), 1 + KEPT_UNREAD, "the newest are kept");
    }

    /// At no step of the write is there no file, or none of the old one's bytes, for a process that dies there.
    #[test]
    fn a_process_that_dies_while_it_replaces_an_unreadable_file_leaves_one() {
        for step in Step::ALL {
            let dir = TestDir::new("aside_dies");
            let (file, why) = unreadable(&dir);
            let dies = faulty_replace(step, Fault::Die);
            assert!(died(|| drop(replace_unreadable(&file, &why, b"new", dies))), "{step:?}");
            let there = fs::read_to_string(&file).expect("there's a file");
            assert_eq!(there, if step.after_rename() { "new" } else { "old" }, "{step:?}");
            assert_eq!(newest(&dir).as_deref(), Some("old"), "{step:?}");
        }
    }

    /// After a write that fails, the old file is there with no copy, and no older copy has gone for it, or the new one
    /// is there and the old one is aside.
    #[test]
    fn a_failed_write_keeps_an_unreadable_file_aside_only_if_the_new_one_is_there() {
        for step in Step::ALL {
            let dir = TestDir::new("aside_fails");
            let (file, why) = unreadable(&dir);
            for number in 1..=KEPT_UNREAD {
                fs::write(dir.path().join(format!("settings.ron.unread.{number}")), "older").expect("write");
            }
            let before = dir.listing();
            let fails = faulty_replace(step, Fault::Fail);
            replace_unreadable(&file, &why, b"new", fails).expect_err("injected");
            let there = fs::read_to_string(&file).expect("there's a file");
            if step.after_rename() {
                assert_eq!((there.as_str(), newest(&dir).as_deref()), ("new", Some("old")), "{step:?}");
                assert_eq!(dir.listing().len(), before.len(), "{step:?}");
            } else {
                assert_eq!((there.as_str(), dir.listing()), ("old", before), "{step:?}");
            }
        }
    }

    /// What can't be read can still be linked, so it has its place until the new file is there.
    #[cfg(unix)]
    #[test]
    fn what_nobody_may_read_stays_in_its_place_until_the_new_file_is_there() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = TestDir::new("aside_no_permission");
        let (file, why) = unreadable(&dir);
        fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).expect("nobody's");
        if fs::read(&file).is_ok() {
            return; // Root reads anything.
        }
        let replace = |file: &Path, bytes: &[u8]| {
            fs::symlink_metadata(file).expect("the old file is still there");
            durable_replace(file, bytes)
        };
        replace_unreadable(&file, &why, b"new", replace).expect("replaced");
        let aside = dir.path().join("settings.ron.unread.1");
        fs::set_permissions(&aside, fs::Permissions::from_mode(0o600)).expect("readable again");
        assert_eq!(fs::read_to_string(aside).expect("kept"), "old");
    }

    /// A write that fails after its rename, with what's there then unreadable too, leaves the old file's only name.
    #[test]
    fn the_old_bytes_stay_if_the_new_file_cant_be_read_back() {
        let dir = TestDir::new("aside_not_read_back");
        let (file, why) = unreadable(&dir);
        let fails = |file: &Path, bytes: &[u8]| {
            durable_replace(file, bytes)?;
            // No system reads a folder as a file.
            fs::remove_file(file)?;
            fs::create_dir(file)?;
            Err(io::Error::other("injected"))
        };
        replace_unreadable(&file, &why, b"new", fails).expect_err("injected");
        assert_eq!(newest(&dir).as_deref(), Some("old"));
    }

    /// The new file can have the old one's length and time, where a volume counts whole seconds. It isn't the old one.
    #[cfg(unix)]
    #[test]
    fn a_new_file_with_the_old_ones_length_and_time_isnt_taken_for_it() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = TestDir::new("aside_same_stamp");
        let (file, why) = unreadable(&dir);
        let fails = |file: &Path, bytes: &[u8]| {
            let time = fs::metadata(file)?.modified()?;
            durable_replace(file, bytes)?;
            File::options().write(true).open(file)?.set_modified(time)?;
            fs::set_permissions(file, fs::Permissions::from_mode(0o000))?;
            Err(io::Error::other("injected"))
        };
        replace_unreadable(&file, &why, b"new", fails).expect_err("injected");
        assert_eq!(newest(&dir).as_deref(), Some("old"));
    }

    /// An old copy that can't be removed keeps none of the others.
    #[test]
    fn an_old_copy_that_wont_go_keeps_no_other() {
        let dir = TestDir::new("aside_wont_go");
        let (file, why) = unreadable(&dir);
        let aside = |number: usize| dir.path().join(format!("settings.ron.unread.{number}"));
        fs::create_dir(aside(1)).expect("a folder, which goes by no file's removal");
        for number in 2..=KEPT_UNREAD + 1 {
            fs::write(aside(number), "older").expect("write");
        }
        replace_unreadable(&file, &why, b"new", durable_replace).expect("replaced");
        let there =
            [1, 2, KEPT_UNREAD, KEPT_UNREAD + 2].map(|number| fs::exists(aside(number)).expect("looked"));
        assert_eq!(there, [true, false, true, true]);
    }

    /// A folder can't have a second name, as no file can on some volumes, so it's renamed, and goes back if the new
    /// file isn't there.
    #[test]
    fn what_cant_be_linked_is_renamed_and_goes_back() {
        let dir = TestDir::new("aside_renamed");
        let file = dir.path().join("settings.ron");
        fs::create_dir(&file).expect("a folder in the file's place");
        fs::write(file.join("inside"), "theirs").expect("something in it");
        let why = io::Error::other("a folder");
        for step in [Step::WriteTemp, Step::Rename] {
            let fails = faulty_replace(step, Fault::Fail);
            replace_unreadable(&file, &why, b"new", fails).expect_err("injected");
            assert_eq!(fs::read_to_string(file.join("inside")).expect("put back"), "theirs");
            assert_eq!(dir.listing(), ["settings.ron"]);
        }
        replace_unreadable(&file, &why, b"new", durable_replace).expect("replaced");
        assert_eq!(fs::read_to_string(&file).expect("the new one"), "new");
        let inside = dir.path().join("settings.ron.unread.1/inside");
        assert_eq!(fs::read_to_string(inside).expect("aside"), "theirs");

        // Not over what somebody else has put there since, if only an empty folder, which Unix renames over.
        fs::remove_file(&file).expect("gone");
        fs::create_dir(&file).expect("a folder again");
        let another = |file: &Path, _: &[u8]| fs::create_dir(file).and(Err(io::Error::other("injected")));
        replace_unreadable(&file, &why, b"new", another).expect_err("injected");
        assert_eq!(dir.listing(), ["settings.ron", "settings.ron.unread.1", "settings.ron.unread.2"]);
    }

    /// Nothing is written in the place of what can be neither linked nor renamed, as a file that's gone by then can't.
    #[test]
    fn what_can_be_neither_linked_nor_renamed_isnt_replaced() {
        let dir = TestDir::new("aside_stuck");
        let over_it = |_: &Path, _: &[u8]| panic!("written over it");
        let why = io::Error::other("held");
        replace_unreadable(&dir.path().join("gone"), &why, b"new", over_it).expect_err("not kept");
    }

    #[test]
    fn a_file_that_cant_be_copied_is_only_logged() {
        let dir = TestDir::new("aside_missing");
        assert_eq!(keep_aside(&dir.path().join("gone"), Aside::Damaged, "test"), None);
    }
}

#[cfg(test)]
mod exhaustion_tests {
    use super::*;
    use crate::test_support::TestDir;

    #[test]
    fn exhausted_numbering_leaves_all_existing_copies_alone() {
        let dir = TestDir::new("aside_exhausted");
        let file = dir.path().join("settings.ron");
        for kind in ["bad", "unread"] {
            fs::write(&file, "damaged").expect("seed");
            let maximum = dir.path().join(format!("settings.ron.{kind}.{}", u64::MAX));
            let first = dir.path().join(format!("settings.ron.{kind}.0"));
            fs::write(&maximum, "retained max").expect("seed");
            fs::write(&first, "retained zero").expect("seed");
            if kind == "bad" {
                assert_eq!(keep_aside(&file, Aside::Damaged, "test"), None);
            } else {
                let why = io::Error::other("held");
                let over_it = |_: &Path, _: &[u8]| panic!("written over it");
                replace_unreadable(&file, &why, b"new", over_it).expect_err("no name to keep it under");
            }
            assert_eq!(fs::read_to_string(&file).expect("source"), "damaged");
            assert_eq!(fs::read_to_string(maximum).expect("max"), "retained max");
            assert_eq!(fs::read_to_string(first).expect("zero"), "retained zero");
        }
    }
}
