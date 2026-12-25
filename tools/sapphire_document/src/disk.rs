//! Writing a person's files: all of it or none of it, and over nothing unchecked.
//!
//! A save goes through a [`Temporary`], renamed over the file, and a new file through [`create_whole`], which
//! links it into place because a link, unlike a rename, fails rather than replace what's there.
//! [`move_whole`] is the same for a move. These are the rules the cooker's own sidecars keep
//! (`sapphire_pipeline::meta`).

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::{fs, io};

/// How many names a save tries for its temporary. Each one taken is someone else's file.
pub const TEMPORARY_NAMES: u32 = 1024;

/// A file of one save's own, written whole beside the one it's to replace and renamed over it: all of it
/// or none of it, keeping the file's mode. Only a name nothing's at will do, so whatever is there already,
/// another save's temporary, a person's file or a link to anything, is left alone, and another editor's save
/// can't write into this one or rename it away. Dropped before it replaces anything, it's gone, and only it.
#[derive(Debug)]
pub struct Temporary {
    pub path: PathBuf,
    replaced: bool,
}

impl Temporary {
    /// Writes `text` beside `target`.
    pub fn beside(target: &Path, text: &str) -> io::Result<Self> {
        Self::beside_bytes(target, text.as_bytes())
    }

    /// Writes arbitrary bytes beside `target`, under the same ownership and replacement rules.
    pub fn beside_bytes(target: &Path, bytes: &[u8]) -> io::Result<Self> {
        Self::write_beside(target, bytes, true)
    }

    /// [`Self::beside`] for what's kept against the editor's own end, not the machine's: a journal's entry, a
    /// session's recording. It isn't flushed to the disk, which on macOS is a full flush of the drive's cache and
    /// takes milliseconds, too long to pay on every frame of a drag. Its rename still makes it whole or not there
    /// however the process ends; a power cut can lose it, or leave it empty.
    pub fn beside_unflushed(target: &Path, text: &str) -> io::Result<Self> {
        Self::write_beside(target, text.as_bytes(), false)
    }

    /// [`Self::beside_unflushed`] for bytes: a journal's copy of a binary document.
    pub fn beside_bytes_unflushed(target: &Path, bytes: &[u8]) -> io::Result<Self> {
        Self::write_beside(target, bytes, false)
    }

    fn write_beside(target: &Path, bytes: &[u8], durable: bool) -> io::Result<Self> {
        let (mut file, temporary) = Self::create(target)?;
        if let Ok(metadata) = fs::metadata(target) {
            file.set_permissions(metadata.permissions())?;
        }
        file.write_all(bytes)?;
        if durable {
            flush(&file)?;
        }
        Ok(temporary)
    }

    fn create(target: &Path) -> io::Result<(fs::File, Self)> {
        for attempt in 0..TEMPORARY_NAMES {
            let path = temporary_path(target, attempt);
            match fs::OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(file) => return Ok((file, Self { path, replaced: false })),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::new(io::ErrorKind::AlreadyExists, "no name left for a temporary beside it"))
    }

    /// Renames it over `target`.
    pub fn replace(mut self, target: &Path) -> io::Result<()> {
        fs::rename(&self.path, target)?;
        self.replaced = true;
        Ok(())
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        if !self.replaced {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// A hidden sibling, which the cook and a watcher's documents pass over. The process's ID keeps two editors
/// off each other's names, for speed: `create_new` is what makes a name this save's own. So a long name gives only
/// its start, to leave room for the rest in the 255 bytes a file system takes.
#[must_use]
pub fn temporary_path(target: &Path, attempt: u32) -> PathBuf {
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    let name = &name[..name.floor_char_boundary(200)];
    target.with_file_name(format!(".{name}.{}.{attempt}.sapphire_editor", std::process::id()))
}

/// A new file holding `bytes`, whole or not at all, which never replaces one: `false` if something's there
/// already. Killed mid-write, it leaves at most a hidden file, which scans pass over. Requires hard
/// links: a filesystem without atomic no-replace publication fails without exposing a partial file.
pub fn create_whole(path: &Path, bytes: &[u8]) -> io::Result<bool> {
    create_whole_with(path, bytes, |source, destination| fs::hard_link(source, destination))
}

fn create_whole_with(
    path: &Path,
    bytes: &[u8],
    publish: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> io::Result<bool> {
    let (mut file, temporary) = Temporary::create(path)?;
    file.write_all(bytes)?;
    flush(&file)?;
    drop(file);
    match publish(&temporary.path, path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        // Without atomic no-replace publication, fail with the original destination untouched.
        // A create_new/write fallback would expose partial bytes to another editor or cook.
        Err(error) => Err(error),
    }
}

/// Flushes `file` to its disk, as far as its volume can: macOS's full flush is refused on some network volumes, which
/// may send the file only at a plain one, so that's where a full server says so.
pub fn flush(file: &fs::File) -> io::Result<()> {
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

/// `fsync`, which [`fs::File::sync_all`] isn't on macOS and iOS.
#[cfg(any(target_os = "macos", target_os = "ios"))]
fn plain_flush(file: &fs::File) -> io::Result<()> {
    use std::os::fd::AsRawFd as _;

    // SAFETY: the descriptor is the open file `file` holds through the call.
    if unsafe { libc::fsync(file.as_raw_fd()) } == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// Nothing more to ask for: [`fs::File::sync_all`] is the plain flush.
#[cfg(not(any(target_os = "macos", target_os = "ios")))]
fn plain_flush(_file: &fs::File) -> io::Result<()> {
    Ok(())
}

/// Moves a regular file to a name nothing's at: `false`, and nothing moved, if something's there.
/// Requires hard links in the same filesystem; unsupported moves fail without a replacing rename.
/// If removing the source fails after linking, both names remain and the error is returned.
pub fn move_whole(from: &Path, to: &Path) -> io::Result<bool> {
    let kind = fs::symlink_metadata(from)?.file_type();
    if !kind.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "only regular files can be moved without replacement",
        ));
    }
    match fs::hard_link(from, to) {
        Ok(()) => fs::remove_file(from).map(|()| true),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        // A check followed by rename could overwrite a file created between the two operations.
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_publication_leaves_no_partial_destination_or_owned_temporary() {
        let target =
            std::env::temp_dir().join(format!("sapphire_document_publication_{}.ron", std::process::id()));
        let result = create_whole_with(&target, b"whole bytes", |staged, target| {
            assert_eq!(fs::read(staged).expect("staged"), b"whole bytes");
            assert!(!target.exists(), "no partially written destination");
            Err(io::Error::new(io::ErrorKind::Unsupported, "no hard links"))
        });
        assert_eq!(result.expect_err("publication refused").kind(), io::ErrorKind::Unsupported);
        assert!(!target.exists());
        assert!(!temporary_path(&target, 0).exists());
    }

    /// `/dev` refuses the full flush on macOS, as some network volumes do.
    #[cfg(unix)]
    #[test]
    fn a_volume_without_the_full_flush_is_no_failure() {
        flush(&fs::File::open("/dev").unwrap()).unwrap();
    }

    /// A network volume can refuse the full flush and send the file only at the plain one, whose failure stands.
    #[test]
    fn a_plain_flush_that_failed_is_a_failure() {
        let refused = Err(io::ErrorKind::Unsupported.into());
        let error = flush_with(refused, || Err(io::ErrorKind::StorageFull.into())).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::StorageFull);
    }
}
