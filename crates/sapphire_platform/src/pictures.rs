//! Pictures the player keeps (M6 W18): where photo mode's pictures go, and how one is written.
//!
//! | Platform | Location |
//! |---|---|
//! | macOS | `~/Pictures/<name>/` |
//! | Windows | Pictures known folder, else `%USERPROFILE%\Pictures\`, under the app name |
//! | Linux | `$XDG_PICTURES_DIR/<name>/`, else the one `user-dirs.dirs` names, else `~/Pictures/<name>/` |
//! | iOS | `Documents/Pictures/` in the app container |
//! | Android | `pictures/` in the app's internal files directory ([`user_dir`]) |
//!
//! Phones keep that file private. For a player capture [`publish_picture`] also asks the OS
//! to put a copy in the gallery. A refused or failed publication leaves the private PNG intact.
//! A sandboxed Mac build would need the pictures entitlement. With no OS location, pictures go
//! under [`user_dir`].

#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "ios")]
mod ios;

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::dirs::user_dir;
use crate::durable::{OsSteps, ReplaceSteps, publish_with};
use crate::system::Os;
use crate::{AppMetadata, PlatformError};

/// Where pictures go, in a folder named for the app: the OS's pictures folder on desktop, the app's own container on
/// phones. Nothing is made until a picture is saved there ([`save_picture`]), so asking costs nothing on disk.
pub fn pictures_dir(metadata: &AppMetadata) -> Result<PathBuf, PlatformError> {
    let read = |path: &Path| std::fs::read_to_string(path).ok();
    let root = os_pictures_root(Os::CURRENT, |name| std::env::var_os(name), read);
    #[cfg(windows)]
    let root = {
        use sdl3_sys::filesystem::{SDL_FOLDER_PICTURES, SDL_GetUserFolder};
        // SAFETY: SDL accepts this folder from any thread. Copy its borrowed path on success.
        let known = unsafe { crate::sdl::borrowed_string(SDL_GetUserFolder(SDL_FOLDER_PICTURES)) };
        windows_pictures_root(known, root)
    };
    Ok(match root {
        Some(root) if matches!(Os::CURRENT, Os::Ios) => root,
        Some(root) => root.join(metadata.name),
        None => user_dir(metadata)?.join("pictures"),
    })
}

/// SDL resolves FOLDERID_Pictures, including redirection. A failed lookup leaves the profile fallback.
#[cfg(any(windows, test))]
fn windows_pictures_root(known: Option<String>, fallback: Option<PathBuf>) -> Option<PathBuf> {
    known.map(PathBuf::from).filter(|path| path.is_absolute()).or(fallback)
}

/// The OS's per-user pictures root, already the app's own on iOS; `None` where pictures go under
/// [`user_dir`]. `env` reads environment variables and `read` a text file, so every branch can be tested on any
/// host. On Linux, `XDG_PICTURES_DIR` from the environment, else from xdg-user-dirs' `user-dirs.dirs` (where a
/// desktop keeps a localized folder's name), else `~/Pictures`.
fn os_pictures_root(
    os: Os,
    env: impl Fn(&str) -> Option<OsString>,
    read: impl Fn(&Path) -> Option<String>,
) -> Option<PathBuf> {
    let absolute = |name| env(name).map(PathBuf::from).filter(|path| path.is_absolute());
    match os {
        Os::MacOs => absolute("HOME").map(|home| home.join("Pictures")),
        // On iOS, HOME is the app's container.
        Os::Ios => absolute("HOME").map(|home| home.join("Documents/Pictures")),
        Os::Windows => absolute("USERPROFILE").map(|profile| profile.join("Pictures")),
        Os::Linux => absolute("XDG_PICTURES_DIR").or_else(|| {
            let home = absolute("HOME")?;
            let config = absolute("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"));
            let named =
                read(&config.join("user-dirs.dirs")).and_then(|text| user_dirs_pictures(&text, &home));
            Some(named.unwrap_or_else(|| home.join("Pictures")))
        }),
        Os::Android => None,
    }
}

/// The pictures folder a `user-dirs.dirs` names, `$HOME` put for `home`: `None` if it names none, or only the
/// home folder itself (xdg-user-dirs' way of turning one off). A shell reads the file too, so a backslash stands
/// before each character of a name that means something there, and the name ends at its quote. A Linux path is
/// absolute when it has a root, which `has_root` reads the same on every host (Windows' `is_absolute` also wants
/// a drive), so the tests run anywhere.
fn user_dirs_pictures(text: &str, home: &Path) -> Option<PathBuf> {
    let value = text.lines().find_map(|line| line.trim().strip_prefix("XDG_PICTURES_DIR="))?;
    let value = value.trim();
    let value = value.strip_prefix('"').unwrap_or(value);
    let (in_home, value) = match value.strip_prefix("$HOME/") {
        Some(rest) => (true, rest),
        None => (false, value),
    };
    let mut name = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next().filter(|&c| c != '"') {
        name.extend(if c == '\\' { chars.next() } else { Some(c) });
    }
    let path = if in_home { home.join(name.trim_start_matches('/')) } else { PathBuf::from(name) };
    (path.has_root() && path != home).then_some(path)
}

/// Writes `png`, an encoded PNG, into `dir`, made if it isn't there, as a new picture named for `seconds`, the
/// calendar's time it was taken (`sapphire_time::calendar_seconds`, rule R2), in UTC
/// (`picture-20261209-123456.png`, then `-2`, `-3` for more in the same second), whole or not at all
/// ([`crate::durable_replace`]) while the process lives. Returns where it went. Each name is claimed before it's written
/// (an empty file made only if none is there), so two pictures saved at once, from two jobs in the same second,
/// never take one name or one temporary file. A process killed between the claim and the rename leaves that
/// empty `picture-*.png` (and perhaps its `.png.tmp`) behind for good, since no later save takes the name again;
/// where only the folder's flush fails, the complete picture is retained with a durability warning.
pub fn save_picture(dir: &Path, png: &[u8], seconds: u64) -> Result<PathBuf, PlatformError> {
    save_with(dir, png, seconds, &mut OsSteps)
}

fn save_with(
    dir: &Path,
    png: &[u8],
    seconds: u64,
    steps: &mut impl ReplaceSteps,
) -> Result<PathBuf, PlatformError> {
    std::fs::create_dir_all(dir).map_err(|source| PlatformError::Io { path: dir.to_owned(), source })?;
    let stem = picture_stem(seconds);
    let io = |path: &Path, source| PlatformError::Io { path: path.to_owned(), source };
    let mut count = 1u32;
    let path = loop {
        let path = match count {
            1 => dir.join(format!("{stem}.png")),
            count => dir.join(format!("{stem}-{count}.png")),
        };
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(_) => break path,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists && count < u32::MAX => count += 1,
            Err(error) => return Err(io(&path, error)),
        }
    };
    if let Err(error) = publish_with(&path, png, steps) {
        let _ = std::fs::remove_file(&path);
        return Err(io(&path, error));
    }
    if let Err(error) = steps.sync_dir(crate::durable::containing_dir(&path)) {
        tracing::warn!(target: crate::LOG_TARGET, %error, path = %path.display(), "picture saved but directory flush failed");
    }
    Ok(path)
}

/// Publish a player's completed [`save_picture`] on the phone's gallery. Call on the writing
/// job, as Android copies the image into MediaStore. Desktop files are already in place.
/// Completion may arrive on an OS callback thread after the job ends. Never wait for it on
/// the frame thread, as iOS may need consent.
pub fn publish_picture(path: &Path, complete: impl Fn(Result<(), String>) + Send + Sync + 'static) {
    #[cfg(target_os = "ios")]
    objc2::rc::autoreleasepool(|_| ios::publish(path, std::sync::Arc::new(complete)));
    #[cfg(target_os = "android")]
    complete(android::publish(path));
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        let _ = path;
        complete(Ok(()));
    }
}

/// `picture-YYYYMMDD-HHMMSS` for `seconds` since the Unix epoch, in UTC.
fn picture_stem(seconds: u64) -> String {
    let (days, of_day) = (seconds / 86_400, seconds % 86_400);
    let (year, month, day) = civil_from_days(days as i64);
    let (hour, minute, second) = (of_day / 3600, of_day / 60 % 60, of_day % 60);
    format!("picture-{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}")
}

/// The proleptic Gregorian date `days` after 1970-01-01 (Howard Hinnant's `civil_from_days`).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let of_era = z.rem_euclid(146_097);
    let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let day_of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * shifted_month + 2) / 5 + 1) as u32;
    let month = if shifted_month < 10 { shifted_month + 3 } else { shifted_month - 9 } as u32;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(vars: &'a [(&str, &str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        |name| vars.iter().find(|(key, _)| *key == name).map(|(_, value)| OsString::from(value))
    }

    #[test]
    fn redirected_windows_pictures_precede_the_profile_fallback() {
        let profile = std::env::temp_dir().join("profile/Pictures");
        let redirected = std::env::temp_dir().join("redirected/Pictures");
        assert_eq!(
            windows_pictures_root(Some(redirected.to_string_lossy().into_owned()), Some(profile.clone())),
            Some(redirected)
        );
        assert_eq!(windows_pictures_root(None, Some(profile.clone())), Some(profile));
    }

    #[test]
    fn linux_reads_the_pictures_folder_xdg_user_dirs_names() {
        let home = Path::new("/home/user");
        assert_eq!(user_dirs_pictures("XDG_PICTURES_DIR=$HOME2/Photos", home), None);
        assert_eq!(user_dirs_pictures("XDG_PICTURES_DIR=$HOME", home), None);
        let text = "# written by xdg-user-dirs-update\nXDG_DESKTOP_DIR=\"$HOME/Desktop\"\nXDG_PICTURES_DIR=\"$HOME/画像\"\n";
        assert_eq!(user_dirs_pictures(text, home), Some(home.join("画像")));
        assert_eq!(user_dirs_pictures("XDG_PICTURES_DIR=\"$HOME/\"", home), None, "turned off");
        assert_eq!(
            user_dirs_pictures("XDG_PICTURES_DIR=\"/srv/pictures\"", home),
            Some("/srv/pictures".into())
        );
        // xdg-user-dirs-update puts a backslash before a shell's own characters, and the value ends at its quote.
        assert_eq!(
            user_dirs_pictures(r#"XDG_PICTURES_DIR="$HOME/My \"best\" \$5 \\ shots" # mine"#, home),
            Some(home.join(r#"My "best" $5 \ shots"#))
        );
        assert_eq!(user_dirs_pictures("XDG_MUSIC_DIR=\"$HOME/Music\"", home), None);
        if cfg!(windows) {
            return;
        }
        let read =
            |path: &Path| (path == Path::new("/home/user/.config/user-dirs.dirs")).then(|| text.to_owned());
        assert_eq!(
            os_pictures_root(Os::Linux, env(&[("HOME", "/home/user")]), read),
            Some(home.join("画像"))
        );
    }

    #[test]
    fn pictures_roots_follow_os_conventions() {
        let absolute = |unix, windows| if cfg!(windows) { windows } else { unix };
        let home = absolute("/home/user", r"C:\Users\user");
        let xdg = absolute("/media/pictures", r"C:\pictures");
        let home_only = [("HOME", home)];
        assert_eq!(
            os_pictures_root(Os::MacOs, env(&home_only), |_| None),
            Some(Path::new(home).join("Pictures"))
        );
        assert_eq!(
            os_pictures_root(Os::Ios, env(&home_only), |_| None),
            Some(Path::new(home).join("Documents/Pictures"))
        );
        assert_eq!(
            os_pictures_root(Os::Linux, env(&home_only), |_| None),
            Some(Path::new(home).join("Pictures"))
        );
        assert_eq!(
            os_pictures_root(Os::Linux, env(&[("HOME", home), ("XDG_PICTURES_DIR", xdg)]), |_| None),
            Some(PathBuf::from(xdg))
        );
        assert_eq!(
            os_pictures_root(Os::Windows, env(&[("USERPROFILE", home)]), |_| None),
            Some(Path::new(home).join("Pictures"))
        );
        assert_eq!(os_pictures_root(Os::Android, env(&home_only), |_| None), None, "the app's own files");
        // Relative or missing values fall back to the app's own directory.
        assert_eq!(os_pictures_root(Os::Linux, env(&[("XDG_PICTURES_DIR", "pictures")]), |_| None), None);
        assert_eq!(os_pictures_root(Os::MacOs, env(&[]), |_| None), None);
    }

    #[test]
    fn a_picture_is_named_for_its_time_and_never_overwrites_another() {
        assert_eq!(picture_stem(0), "picture-19700101-000000");
        // 2026-12-09 12:34:56 UTC.
        assert_eq!(picture_stem(1_796_819_696), "picture-20261209-123456");
        assert_eq!(picture_stem(951_782_400), "picture-20000229-000000", "a leap day");

        let dir = std::env::temp_dir().join(format!("sapphire-pictures-{}", std::process::id())).join("new");
        let first = save_picture(&dir, b"one", 1_796_819_696).unwrap();
        let second = save_picture(&dir, b"two", 1_796_819_696).unwrap();
        assert_eq!(first.file_name().unwrap(), "picture-20261209-123456.png");
        assert_eq!(second.file_name().unwrap(), "picture-20261209-123456-2.png");
        assert_eq!(std::fs::read(&first).unwrap(), b"one");
        assert_eq!(std::fs::read(&second).unwrap(), b"two");
        std::fs::remove_dir_all(dir.parent().unwrap()).unwrap();
    }

    #[test]
    fn only_an_unpublished_claim_is_removed() {
        struct Fail(bool);
        impl ReplaceSteps for Fail {
            fn rename(&mut self, temp: &Path, target: &Path) -> std::io::Result<()> {
                if self.0 {
                    return Err(std::io::Error::other("rename failed"));
                }
                OsSteps.rename(temp, target)
            }
            fn sync_dir(&mut self, _: &Path) -> std::io::Result<()> {
                Err(std::io::Error::other("flush failed"))
            }
        }
        let dir = std::env::temp_dir().join(format!("sapphire-picture-flush-{}", std::process::id()));
        assert!(save_with(&dir, b"picture", 0, &mut Fail(true)).is_err());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let file = save_with(&dir, b"picture", 0, &mut Fail(false)).unwrap();
        assert_eq!(std::fs::read(file).unwrap(), b"picture");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pictures_saved_at_once_in_one_second_each_keep_their_own() {
        let dir = std::env::temp_dir().join(format!("sapphire-pictures-at-once-{}", std::process::id()));
        let saved: Vec<PathBuf> = std::thread::scope(|scope| {
            let jobs: Vec<_> = (0..8u8)
                .map(|job| {
                    let dir = &dir;
                    scope.spawn(move || {
                        let png = vec![job; 64 * 1024];
                        (save_picture(dir, &png, 1_796_819_696).unwrap(), png)
                    })
                })
                .collect();
            jobs.into_iter()
                .map(|job| {
                    let (path, png) = job.join().unwrap();
                    assert_eq!(std::fs::read(&path).unwrap(), png, "{}", path.display());
                    path
                })
                .collect()
        });
        let mut names: Vec<_> = saved.iter().map(|path| path.file_name().unwrap().to_owned()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), 8, "every picture its own name");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 8, "and nothing else left");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
