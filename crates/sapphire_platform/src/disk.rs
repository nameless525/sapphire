//! What a directory's disk can take, and keeping a directory out of the OS's backup (M4 P4): what a patch asks
//! before it assembles packs, and of the directory it installs into. A copy that shares the disk's blocks
//! ([`clone_file`], M6 K2b): what a patch installs a pack's new part from.

use std::io;
use std::path::Path;

/// Bytes the volume holding `path` has free for this app: what the OS lets an unprivileged process write, not
/// the blocks reserved for its own use. `path` must exist.
pub fn free_space(path: &Path) -> io::Result<u64> {
    os_free_space(path)
}

#[cfg(unix)]
fn os_free_space(path: &Path) -> io::Result<u64> {
    let stats = file_system(path)?;
    // The fields' widths differ by OS; both are at most 64 bits.
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    let (available, unit) = (stats.f_bavail, u64::from(stats.f_bsize));
    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    #[expect(clippy::useless_conversion, reason = "u64 on some targets, narrower on others")]
    let (available, unit) = (u64::from(stats.f_bavail), u64::from(stats.f_frsize));
    Ok(available.saturating_mul(unit))
}

/// Apple's `statvfs` counts blocks in 32 bits, which wrap at 16 TiB of 4 KiB blocks: a big disk read as nearly full.
/// Its `statfs` counts them in 64.
#[cfg(any(target_os = "macos", target_os = "ios"))]
use libc::statfs as query_file_system;
#[cfg(all(unix, not(any(target_os = "macos", target_os = "ios"))))]
use libc::statvfs as query_file_system;

/// What the OS says of the volume holding `path`.
#[cfg(unix)]
fn file_system(path: &Path) -> io::Result<query_file_system> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let path = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "a path with a NUL byte"))?;
    // SAFETY: the struct is plain old data, which zeroes make valid, and the call writes it whole on success.
    let mut stats: query_file_system = unsafe { std::mem::zeroed() };
    // SAFETY: `path` is a valid C string, and `stats` a valid place to write one of the call's structs.
    if unsafe { query_file_system(path.as_ptr(), &raw mut stats) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(stats)
}

#[cfg(windows)]
fn os_free_space(path: &Path) -> io::Result<u64> {
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    let wide = crate::wide::wide_path(path)?;
    let mut available = 0u64;
    // SAFETY: `wide` is NUL-terminated, and the one out-pointer given is valid; the others may be null.
    let ok = unsafe {
        GetDiskFreeSpaceExW(wide.as_ptr(), &raw mut available, std::ptr::null_mut(), std::ptr::null_mut())
    };
    if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(available) }
}

/// Whether `error`, a read's, says the storage lost what was there (a bad sector, a damaged file), rather than that this
/// process can't read it just now: no permission, a locked device, too many files open.
pub fn is_media_error(error: &io::Error) -> bool {
    /// `EIO`.
    #[cfg(unix)]
    const LOST: &[i32] = &[libc::EIO];
    /// `ERROR_CRC`, `ERROR_SECTOR_NOT_FOUND`, `ERROR_READ_FAULT`, `ERROR_IO_DEVICE`, `ERROR_FILE_CORRUPT` and
    /// `ERROR_DISK_CORRUPT`.
    #[cfg(not(unix))]
    const LOST: &[i32] = &[23, 27, 30, 1117, 1392, 1393];
    error.raw_os_error().is_some_and(|code| LOST.contains(&code))
}

/// Whether `a` and `b`, which must exist, are on one device: what decides whether one full flush of a file in `b`
/// persists what was flushed only to the disk in `a` ([`crate::sync_for_commit`], M6 K2d). Their device ids on Unix,
/// links followed. Windows answers true without asking: there every flush is the full one, so nothing rests on it.
pub fn same_device(a: &Path, b: &Path) -> io::Result<bool> {
    os_same_device(a, b)
}

#[cfg(unix)]
fn os_same_device(a: &Path, b: &Path) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt as _;

    Ok(std::fs::metadata(a)?.dev() == std::fs::metadata(b)?.dev())
}

#[cfg(not(unix))]
fn os_same_device(a: &Path, b: &Path) -> io::Result<bool> {
    // Checked as Unix would, so a missing path fails the same everywhere.
    std::fs::metadata(a)?;
    std::fs::metadata(b)?;
    Ok(true)
}

/// Keeps `dir` and everything in it out of the OS's backups, for data the app fetches again: on iOS,
/// `NSURLIsExcludedFromBackupKey`, which Apple asks of anything downloaded into Application Support (iCloud
/// and the computer's backups). Nothing elsewhere: Android's backup rules leave the directory out in the
/// manifest's own `data_extraction_rules.xml` and `backup_rules.xml`, and a desktop has no backup of its
/// own. `dir` must exist.
pub fn exclude_from_backup(dir: &Path) -> io::Result<()> {
    os_exclude_from_backup(dir)
}

#[cfg(target_os = "ios")]
fn os_exclude_from_backup(dir: &Path) -> io::Result<()> {
    use objc2_foundation::{NSNumber, NSString, NSURL, NSURLIsExcludedFromBackupKey};

    let url = NSURL::fileURLWithPath_isDirectory(&NSString::from_str(&dir.to_string_lossy()), true);
    let excluded = NSNumber::numberWithBool(true);
    // SAFETY: the key's value is an NSNumber holding a bool, as Foundation documents it; the key is
    // Foundation's own constant.
    unsafe { url.setResourceValue_forKey_error(Some(&excluded), NSURLIsExcludedFromBackupKey) }
        .map_err(|error| io::Error::other(error.localizedDescription().to_string()))
}

#[cfg(not(target_os = "ios"))]
fn os_exclude_from_backup(dir: &Path) -> io::Result<()> {
    // Checked as iOS would, so a missing directory fails the same everywhere.
    std::fs::metadata(dir).map(|_| ())
}

/// Makes `to`, which mustn't exist, a copy of `from` that shares its blocks on the disk until either is written
/// (copy-on-write): APFS's `clonefile` on macOS and iOS, `FICLONE` on Linux and Android where the filesystem has it
/// (Btrfs, XFS, bcachefs). It takes about as long for a gigabyte as for a byte, and writes to either afterwards
/// are its own. `to` is a file of this process's, writable whatever `from`'s mode (an app bundle's files are
/// read-only).
///
/// Fails with [`io::ErrorKind::Unsupported`] where it can't clone: a filesystem without clones (ext4, F2FS, NTFS,
/// FAT), `from` and `to` on different volumes, Android, whose policy refuses apps the call, or Windows, which isn't
/// asked (ReFS's block cloning is a server's).
/// The caller copies instead, and `to` isn't left behind. Any other error is the filesystem's.
///
/// A clone isn't durable by itself: flush `to` ([`std::fs::File::sync_all`]) and its directory as for any new file.
pub fn clone_file(from: &Path, to: &Path) -> io::Result<()> {
    os_clone_file(from, to)
}

/// Whether `error` says the OS or the filesystem can't clone this pair, rather than that something is wrong with
/// either file: `ENOTSUP` and `EOPNOTSUPP` (no clones here), `EXDEV` (two volumes), `ENOTTY` and `EINVAL` (Linux's
/// answer from a filesystem that doesn't know `FICLONE`, or a file it can't clone).
#[cfg(unix)]
fn cannot_clone(error: &io::Error) -> bool {
    let unsupported = [libc::ENOTSUP, libc::EOPNOTSUPP, libc::EXDEV, libc::ENOTTY, libc::EINVAL];
    error.raw_os_error().is_some_and(|code| unsupported.contains(&code))
}

/// `error` as the caller reads it: [`io::ErrorKind::Unsupported`] if the pair can't be cloned, else as it is.
#[cfg(unix)]
fn clone_error(error: io::Error) -> io::Error {
    if cannot_clone(&error) {
        io::Error::new(io::ErrorKind::Unsupported, format!("this disk can't clone the file: {error}"))
    } else {
        error
    }
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn os_clone_file(from: &Path, to: &Path) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;

    let c_path = |path: &Path| {
        CString::new(path.as_os_str().as_bytes())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "a path with a NUL byte"))
    };
    let (source, target) = (c_path(from)?, c_path(to)?);
    // SAFETY: both are valid C strings that outlive the call; no flags.
    if unsafe { libc::clonefile(source.as_ptr(), target.as_ptr(), 0) } != 0 {
        return Err(clone_error(io::Error::last_os_error()));
    }
    // The clone takes `from`'s mode with its blocks: one a bundle shipped read-only is made writable by its owner.
    let made = || -> io::Result<()> {
        let mut permissions = std::fs::metadata(to)?.permissions();
        if permissions.mode() & 0o200 == 0 {
            permissions.set_mode(permissions.mode() | 0o200);
            std::fs::set_permissions(to, permissions)?;
        }
        Ok(())
    };
    made().inspect_err(|_| {
        let _ = std::fs::remove_file(to);
    })
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn os_clone_file(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::fd::AsRawFd;

    let source = std::fs::File::open(from)?;
    let target = std::fs::OpenOptions::new().write(true).create_new(true).open(to)?;
    // SAFETY: both descriptors are open files this function holds through the call; `FICLONE` takes the source's
    // descriptor as its argument.
    let cloned = unsafe { libc::ioctl(target.as_raw_fd(), libc::FICLONE, source.as_raw_fd()) };
    if cloned == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    // Both files are open as the call needs them, so this is the system's policy on the call itself: Android's
    // refuses it to every app, whatever the filesystem.
    let error = if error.raw_os_error() == Some(libc::EACCES) {
        io::Error::new(io::ErrorKind::Unsupported, format!("this system refuses clones: {error}"))
    } else {
        clone_error(error)
    };
    drop(target);
    let _ = std::fs::remove_file(to);
    Err(error)
}

#[cfg(not(any(target_os = "macos", target_os = "ios", target_os = "linux", target_os = "android")))]
fn os_clone_file(from: &Path, _to: &Path) -> io::Result<()> {
    // Checked as a cloning OS would, so a missing source fails the same everywhere.
    std::fs::metadata(from)?;
    Err(io::Error::new(io::ErrorKind::Unsupported, "this OS isn't asked to clone files"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only the storage's own failure says a file's bytes are gone: one that can't be opened may be whole.
    #[test]
    fn a_file_that_cannot_be_opened_is_no_media_error() {
        let missing = std::fs::File::open(std::env::temp_dir().join("sapphire_platform-none"))
            .expect_err("no such file");
        assert!(!is_media_error(&missing));
        assert!(!is_media_error(&io::ErrorKind::PermissionDenied.into()));
        #[cfg(unix)]
        for (code, lost) in
            [(libc::EIO, true), (libc::EACCES, false), (libc::EPERM, false), (libc::EMFILE, false)]
        {
            assert_eq!(is_media_error(&io::Error::from_raw_os_error(code)), lost, "{code}");
        }
    }

    /// A directory and one inside it are on one device; a missing path fails. On Unix, `/dev` is a device of its
    /// own (devfs on macOS, devtmpfs on Linux), so the temporary directory isn't on it.
    #[test]
    fn a_directory_and_its_own_are_on_one_device() {
        let dir = std::env::temp_dir().join(format!("sapphire_platform-device-{}", std::process::id()));
        let inner = dir.join("packs");
        std::fs::create_dir_all(&inner).expect("makes the directories");
        assert!(same_device(&dir, &inner).expect("both exist"));
        assert!(same_device(&dir, &dir.join("missing")).is_err());
        #[cfg(unix)]
        assert!(!same_device(&dir, Path::new("/dev")).expect("both exist"), "/dev is a device of its own");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_directory_has_free_space_and_a_missing_one_fails() {
        let dir = std::env::temp_dir();
        let free = free_space(&dir).expect("the temporary directory's volume");
        assert!(free > 0, "{free} bytes free");
        assert!(free_space(&dir.join("sapphire_platform_no_such_dir")).is_err());
        assert!(exclude_from_backup(&dir).is_ok());
        assert!(exclude_from_backup(&dir.join("sapphire_platform_no_such_dir")).is_err());
    }

    /// Windows' own calls read a plain path to its 260th unit, where `std`'s go on: a file is replaced, and its disk
    /// asked, in a folder past that.
    #[cfg(windows)]
    #[test]
    fn a_folder_past_260_characters_is_written_and_asked() {
        let root = std::env::temp_dir().join(format!("sapphire_platform-deep-{}", std::process::id()));
        let deep = (0..5).fold(root.clone(), |path, _| path.join("d".repeat(60)));
        std::fs::create_dir_all(&deep).expect("makes the folders");
        let file = deep.join("picture.png");
        for bytes in [b"one", b"two"] {
            crate::durable_replace(&file, bytes).expect("replaces the file");
            assert_eq!(std::fs::read(&file).expect("reads it"), bytes);
        }
        assert!(free_space(&deep).expect("the volume's free space") > 0);
        std::fs::remove_dir_all(&root).expect("removes the folders");
    }

    /// A clone reads as its source and is written apart from it, even from a read-only source; where the disk can't
    /// clone, it says so and leaves nothing. This Mac's temporary directory is APFS, which clones.
    #[test]
    fn a_clone_is_a_copy_of_its_own_or_refused_cleanly() {
        let dir = std::env::temp_dir().join(format!("sapphire_platform_clone_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("makes a directory");
        let (from, to) = (dir.join("from"), dir.join("to"));
        let bytes: Vec<u8> = (0..70_000u32).map(|n| (n * 7 % 251) as u8).collect();
        std::fs::write(&from, &bytes).expect("writes the source");
        let mut read_only = std::fs::metadata(&from).expect("the source").permissions();
        read_only.set_readonly(true);
        std::fs::set_permissions(&from, read_only).expect("makes the source read-only");

        match clone_file(&from, &to) {
            Ok(()) => {
                assert_eq!(std::fs::read(&to).expect("reads the clone"), bytes);
                let mut clone = std::fs::OpenOptions::new().write(true).open(&to).expect("a writable clone");
                io::Write::write_all(&mut clone, b"changed").expect("writes the clone");
                drop(clone);
                assert_eq!(std::fs::read(&from).expect("reads the source"), bytes, "the source is untouched");
                let error = clone_file(&from, &to).expect_err("the target exists");
                assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
            }
            Err(error) if cfg!(target_os = "macos") => {
                panic!("macOS's temporary directory is APFS, which clones: {error}")
            }
            Err(error) => {
                assert_eq!(error.kind(), io::ErrorKind::Unsupported, "{error}");
                assert!(!to.exists(), "a refused clone leaves nothing");
            }
        }
        assert!(
            clone_file(&dir.join("missing"), &dir.join("other"))
                .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
        );
        let mut writable = std::fs::metadata(&from).expect("the source").permissions();
        #[expect(clippy::permissions_set_readonly_false, reason = "the test's own file, removed next")]
        writable.set_readonly(false);
        let _ = std::fs::set_permissions(&from, writable);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
