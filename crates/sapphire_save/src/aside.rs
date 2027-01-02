//! Keeping a damaged file rather than overwriting it, so a player or a bug report can still have
//! what it held.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use crate::LOG_TARGET;

/// How many damaged copies of one file stay on disk, the newest. A file that keeps going bad must
/// not fill a phone.
pub const KEPT_ASIDE: usize = 8;

/// Copies `file` to `<file>.bad.<n>`, numbered past any earlier copy, and logs it. It's a copy so
/// that a process dying right after leaves the damaged file where the next load sees it again,
/// never no file at all. The copy is on the disk before this returns, since the caller replaces the
/// file next, and a file whose newest copy already holds the same bytes isn't copied again: a full disk
/// can fail its replacement time after time. A failure is logged and returned as `None`: a player
/// can't be stuck on a file that can't even be copied.
pub(crate) fn keep_aside(file: &Path, why: &str) -> Option<PathBuf> {
    match copy_aside(file) {
        Ok(aside) => {
            tracing::warn!(
                target: LOG_TARGET,
                file = %file.display(),
                aside = %aside.display(),
                why,
                "kept a damaged file aside"
            );
            Some(aside)
        }
        Err(error) => {
            tracing::error!(
                target: LOG_TARGET,
                file = %file.display(),
                %error,
                why,
                "couldn't keep a damaged file aside; it will be replaced"
            );
            None
        }
    }
}

/// Has `write` put a new file in the place of `file`, which can't be read and so can't be copied: it's
/// renamed first, to the name its next copy would have, and keeps its bytes whatever they are. If it can't be
/// renamed, nothing is written, and if `write` fails with no new file there, it's put back. It's logged once
/// it's aside for good.
pub(crate) fn replace_unreadable(
    file: &Path,
    why: &io::Error,
    write: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let moved = Asides::of(file).and_then(|asides| {
        let aside = asides.next()?;
        fs::rename(file, &aside).map(|()| (asides, aside))
    });
    let (asides, aside) = moved.map_err(|error| {
        io::Error::new(error.kind(), format!("the file there can't be read ({why}) or moved aside ({error})"))
    })?;
    let written = write();
    if written.is_err() && matches!(fs::exists(file), Ok(false)) && fs::rename(&aside, file).is_ok() {
        return written;
    }
    tracing::warn!(
        target: LOG_TARGET,
        file = %file.display(),
        aside = %aside.display(),
        %why,
        "moved a file that can't be read aside"
    );
    asides.prune();
    written
}

fn copy_aside(file: &Path) -> io::Result<PathBuf> {
    let asides = Asides::of(file)?;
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

/// What of a file is kept aside already, by number, the oldest first.
struct Asides<'a> {
    dir: &'a Path,
    prefix: String,
    numbers: Vec<u64>,
}

impl<'a> Asides<'a> {
    fn of(file: &'a Path) -> io::Result<Self> {
        let dir = file.parent().ok_or_else(|| io::Error::other("the file has no directory"))?;
        let name = file.file_name().and_then(OsStr::to_str).ok_or_else(|| io::Error::other("not UTF-8"))?;
        let prefix = format!("{name}.bad.");
        let mut numbers: Vec<u64> = fs::read_dir(dir)?
            .filter_map(Result::ok)
            .filter_map(|entry| entry.file_name().to_str()?.strip_prefix(&prefix)?.parse().ok())
            .collect();
        numbers.sort_unstable();
        Ok(Self { dir, prefix, numbers })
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
            .ok_or_else(|| io::Error::other("damaged-file numbering is exhausted"))
    }

    /// Removes the oldest, now that there's a new one: it and the newest of these make up the kept.
    fn prune(&self) {
        let oldest_kept = (self.numbers.len() + 1).saturating_sub(KEPT_ASIDE);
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
    use super::*;
    use crate::test_support::TestDir;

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
        let first = keep_aside(&file, "test").expect("keep");
        fs::write(&file, "second").expect("write");
        for _ in 0..=KEPT_ASIDE {
            assert_eq!(keep_aside(&file, "test"), Some(dir.path().join("settings.ron.bad.2")));
        }
        assert_eq!(fs::read_to_string(first).expect("the first damage is kept"), "first");
    }

    #[test]
    fn copies_are_numbered_and_only_the_newest_stay() {
        let dir = TestDir::new("aside");
        let file = dir.path().join("settings.ron");
        for round in 1..=KEPT_ASIDE + 3 {
            fs::write(&file, round.to_string()).expect("write");
            let aside = keep_aside(&file, "test").expect("keep");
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
        assert_eq!(keep_aside(&file, "test"), Some(dir.path().join("a.ron.bad.1")));
    }

    /// A file that can't be read is known by its name alone, so one that can stands in for it.
    #[test]
    fn an_unreadable_file_makes_room_for_the_new_one_and_keeps_its_bytes() {
        let dir = TestDir::new("aside_unreadable");
        let file = dir.path().join("settings.ron");
        let why = io::Error::other("held");
        for round in 1..=KEPT_ASIDE + 1 {
            fs::write(&file, format!("old {round}")).expect("write");
            replace_unreadable(&file, &why, || fs::write(&file, "new")).expect("replaced");
            assert_eq!(fs::read_to_string(&file).expect("read"), "new");
            let aside = dir.path().join(format!("settings.ron.bad.{round}"));
            assert_eq!(fs::read_to_string(aside).expect("aside"), format!("old {round}"));
        }
        assert_eq!(dir.listing().len(), 1 + KEPT_ASIDE, "the newest are kept");
    }

    /// The old file or the new one is there after a write that fails, and no older copy has gone for it.
    #[test]
    fn an_unreadable_file_goes_back_unless_the_new_one_is_there() {
        let dir = TestDir::new("aside_back");
        let file = dir.path().join("settings.ron");
        fs::write(&file, "old").expect("write");
        for number in 1..=KEPT_ASIDE {
            fs::write(dir.path().join(format!("settings.ron.bad.{number}")), "older").expect("write");
        }
        let before = dir.listing();
        let why = io::Error::other("held");
        let full = || io::Error::from(io::ErrorKind::StorageFull);
        let error = replace_unreadable(&file, &why, || Err(full())).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::StorageFull);
        assert_eq!(fs::read_to_string(&file).expect("put back"), "old");
        assert_eq!(dir.listing(), before);

        // A write's last step, the directory's flush, can fail with the new file in its place.
        replace_unreadable(&file, &why, || fs::write(&file, "new").and(Err(full()))).unwrap_err();
        assert_eq!(fs::read_to_string(&file).expect("the new one"), "new");
        let aside = dir.path().join(format!("settings.ron.bad.{}", KEPT_ASIDE + 1));
        assert_eq!(fs::read_to_string(aside).expect("aside"), "old");
    }

    #[test]
    fn a_file_that_cant_be_copied_is_only_logged() {
        let dir = TestDir::new("aside_missing");
        assert_eq!(keep_aside(&dir.path().join("gone"), "test"), None);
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
        let maximum = dir.path().join(format!("settings.ron.bad.{}", u64::MAX));
        let first = dir.path().join("settings.ron.bad.0");
        for (path, bytes) in [(&file, "damaged"), (&maximum, "retained max"), (&first, "retained zero")] {
            fs::write(path, bytes).expect("seed");
        }
        assert_eq!(keep_aside(&file, "test"), None);
        let why = io::Error::other("held");
        replace_unreadable(&file, &why, || panic!("written over it")).expect_err("no place to move it to");
        assert_eq!(fs::read_to_string(file).expect("source"), "damaged");
        assert_eq!(fs::read_to_string(maximum).expect("max"), "retained max");
        assert_eq!(fs::read_to_string(first).expect("zero"), "retained zero");
    }
}
