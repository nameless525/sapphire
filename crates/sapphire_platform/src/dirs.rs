//! Writable per-user directories: the `user://` root of spec §5.1 and its cache.
//!
//! Both are plain functions of the app's [`AppMetadata`], so crash reporting can find
//! them before SDL starts (from `fn main`, or the Android `init` hook).

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use sdl3_sys::filesystem::SDL_GetPrefPath;

use crate::system::Os;
use crate::{AppMetadata, PlatformError, sdl};

/// The writable directory for settings and saves, from XDG on Linux (ignoring relative
/// values) and `SDL_GetPrefPath` elsewhere. It exists on
/// return, and [`Platform::user_dir`](crate::Platform::user_dir) is the same path.
///
/// | Platform | Location |
/// |---|---|
/// | macOS | `~/Library/Application Support/<organization>/<name>/` |
/// | Windows | `%APPDATA%\<organization>\<name>\` (roams with the user profile) |
/// | Linux | `$XDG_DATA_HOME/<organization>/<name>/` (`~/.local/share/...`) |
/// | iOS | `Library/Application Support/<organization>/<name>/` in the app container (backed up) |
/// | Android | the app's internal files directory |
///
/// Changing [`AppMetadata::organization`] or [`AppMetadata::name`] moves the directory,
/// and so loses existing user data. Needs no SDL initialization: call it from `fn main`
/// before [`run`](crate::run), or from the `init` hook of
/// [`export_android_main!`](crate::export_android_main).
pub fn user_dir(metadata: &AppMetadata) -> Result<PathBuf, PlatformError> {
    // SDL 3.4.18 accepts relative XDG values and creates directories in the launch
    // directory before returning. Resolve the root first, without changing the environment.
    let dir = if Os::CURRENT == Os::Linux {
        let root = linux_data_root(|key| std::env::var_os(key)).ok_or(PlatformError::NoUserDirectory)?;
        root.join(metadata.organization).join(metadata.name)
    } else {
        let organization = sdl::c_string_lossy(metadata.organization);
        let name = sdl::c_string_lossy(metadata.name);
        // SAFETY: both are valid C strings; we take ownership of the returned SDL allocation.
        let path = unsafe { sdl::owned_string(SDL_GetPrefPath(organization.as_ptr(), name.as_ptr())) }
            .ok_or_else(|| sdl::error("SDL_GetPrefPath"))?;
        PathBuf::from(path)
    };
    // Cocoa's SDL_GetPrefPath can return a path even when mkdir failed.
    create_dir(&dir)?;
    Ok(dir)
}

fn linux_data_root(env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let absolute = |name| env(name).map(PathBuf::from).filter(|path| path.is_absolute());
    absolute("XDG_DATA_HOME").or_else(|| absolute("HOME").map(|home| home.join(".local/share")))
}

/// The writable directory for data the engine can rebuild: pipeline caches, logs and
/// crash dumps. It exists on return, and
/// [`Platform::cache_dir`](crate::Platform::cache_dir) is the same path.
///
/// Unlike [`user_dir`], it is never backed up or roamed, and mobile OSes may empty it
/// when storage runs low.
///
/// | Platform | Location |
/// |---|---|
/// | macOS, iOS | `~/Library/Caches/<organization>/<name>/` (in the app container on iOS) |
/// | Windows | `%LOCALAPPDATA%\<organization>\<name>\` |
/// | Linux | `$XDG_CACHE_HOME/<organization>/<name>/` (`~/.cache/...`) |
/// | Android | the app's cache directory (`Context.getCacheDir()`) |
///
/// If the OS location can't be determined, it falls back to `cache/` inside
/// [`user_dir`]. Like `user_dir`, it needs no SDL initialization.
pub fn cache_dir(metadata: &AppMetadata) -> Result<PathBuf, PlatformError> {
    let dir = match os_cache_root(Os::CURRENT, |name| std::env::var_os(name)) {
        Some(root) if Os::CURRENT == Os::Android => root,
        Some(root) => root.join(metadata.organization).join(metadata.name),
        None => user_dir(metadata)?.join("cache"),
    };
    create_dir(&dir)?;
    Ok(dir)
}

fn create_dir(dir: &Path) -> Result<(), PlatformError> {
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::DirBuilderExt;
        // Preserve SDL's private mode for newly created user directories.
        builder.mode(0o700);
    }
    builder.recursive(true).create(dir).map_err(|source| PlatformError::Io { path: dir.to_owned(), source })
}

/// The OS's per-user cache root, which is already app-specific on Android. `env` reads
/// environment variables, so every branch can be tested on any host.
fn os_cache_root(os: Os, env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let absolute = |name| env(name).map(PathBuf::from).filter(|path| path.is_absolute());
    match os {
        // On iOS, HOME is the app's container.
        Os::MacOs | Os::Ios => absolute("HOME").map(|home| home.join("Library/Caches")),
        Os::Windows => absolute("LOCALAPPDATA"),
        Os::Linux => absolute("XDG_CACHE_HOME").or_else(|| absolute("HOME").map(|home| home.join(".cache"))),
        Os::Android => android_cache_dir(),
    }
}

#[cfg(target_os = "android")]
fn android_cache_dir() -> Option<PathBuf> {
    use sdl3_sys::system::SDL_GetAndroidCachePath;
    // SAFETY: SDL_GetAndroidCachePath returns null or a string SDL caches for the
    // process; it needs only the JNI setup SDLActivity does before `SDL_main`.
    unsafe { sdl::borrowed_string(SDL_GetAndroidCachePath()) }.map(PathBuf::from)
}

#[cfg(not(target_os = "android"))]
fn android_cache_dir() -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(vars: &'a [(&str, &str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        |name| vars.iter().find(|(key, _)| *key == name).map(|(_, value)| OsString::from(value))
    }

    #[test]
    fn cache_roots_follow_os_conventions() {
        // Locations must be absolute by the host's rules (a Windows path needs a drive), so
        // every OS's branch is checked with paths that are absolute on this host.
        let absolute = |unix, windows| if cfg!(windows) { windows } else { unix };
        let home = absolute("/home/ana", r"C:\Users\ana");
        let xdg_cache = absolute("/cache", r"C:\cache");
        let local_app_data = absolute("/home/ana/AppData/Local", r"C:\Users\ana\AppData\Local");

        let home_only = [("HOME", home)];
        let caches = Path::new(home).join("Library/Caches");
        assert_eq!(os_cache_root(Os::MacOs, env(&home_only)), Some(caches.clone()));
        assert_eq!(os_cache_root(Os::Ios, env(&home_only)), Some(caches));
        assert_eq!(os_cache_root(Os::Linux, env(&home_only)), Some(Path::new(home).join(".cache")));
        assert_eq!(
            os_cache_root(Os::Linux, env(&[("HOME", home), ("XDG_CACHE_HOME", xdg_cache)])),
            Some(PathBuf::from(xdg_cache))
        );
        assert_eq!(
            os_cache_root(Os::Windows, env(&[("LOCALAPPDATA", local_app_data)])),
            Some(PathBuf::from(local_app_data))
        );
    }

    #[test]
    fn relative_or_missing_locations_fall_back() {
        // XDG says relative values must be ignored.
        assert_eq!(os_cache_root(Os::Linux, env(&[("XDG_CACHE_HOME", "cache")])), None);
        assert_eq!(os_cache_root(Os::MacOs, env(&[])), None);
        assert_eq!(os_cache_root(Os::Windows, env(&[("LOCALAPPDATA", "relative")])), None);
    }

    #[test]
    fn linux_data_root_ignores_empty_and_relative_overrides() {
        let home = if cfg!(windows) { r"C:\home" } else { "/home" };
        let fallback = Path::new(home).join(".local/share");
        for xdg in ["", "data", "../data"] {
            assert_eq!(
                linux_data_root(env(&[("XDG_DATA_HOME", xdg), ("HOME", home)])),
                Some(fallback.clone())
            );
        }
        assert_eq!(linux_data_root(env(&[("HOME", home)])), Some(fallback));
        assert_eq!(linux_data_root(env(&[("XDG_DATA_HOME", home)])), Some(PathBuf::from(home)));
        assert_eq!(linux_data_root(env(&[("HOME", "relative")])), None);
    }

    // Keep child harness lines out of the parent's test report. A stale --exact
    // name also exits successfully, so check that the directory probe actually ran.
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    fn check_probe(output: std::process::Output) {
        assert!(
            output.status.success()
                && String::from_utf8_lossy(&output.stdout).contains("test result: ok. 1 passed;"),
            "{output:?}"
        );
    }

    /// Set HOME before SDL or Cocoa reads it. Each launch starts in its own working directory.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn checks_the_user_directory_before_returning_it() {
        const EXPECTED: &str = "SAPPHIRE_TEST_USER_DIR";
        if let Some(expected) = std::env::var_os(EXPECTED) {
            let app = PathBuf::from(expected);
            let result = user_dir(&AppMetadata {
                name: "App",
                organization: "Org",
                identifier: "dev.sapphire.dir_probe",
                version: "0.0.0",
            });
            if app.is_file() || app.parent().is_some_and(Path::is_file) {
                assert!(matches!(result, Err(PlatformError::Io { path, .. }) if path == app));
            } else {
                assert_eq!(result.expect("user directory"), app);
                assert!(app.is_dir());
            }
            return;
        }
        let home = std::env::temp_dir().join(format!("sapphire_dirs_{}", std::process::id()));
        let base = if cfg!(target_os = "macos") { "Library/Application Support" } else { ".local/share" };
        let org = home.join(base).join("Org");
        let app = org.join("App");
        let launch = |from: &str, xdg: &str| {
            let cwd = home.join(from);
            std::fs::create_dir_all(&cwd).expect("working directory");
            let output = std::process::Command::new(std::env::current_exe().expect("test program"))
                .args(["--exact", "dirs::tests::checks_the_user_directory_before_returning_it"])
                .current_dir(&cwd)
                .env("HOME", &home)
                .env("CFFIXED_USER_HOME", &home)
                .env("XDG_DATA_HOME", xdg)
                .env(EXPECTED, &app)
                .output()
                .expect("launch");
            check_probe(output);
            assert!(!cwd.join("relative").exists());
        };
        for path in [&org, &app] {
            std::fs::create_dir_all(path.parent().expect("parent")).expect("parent directory");
            std::fs::write(path, b"file").expect("block");
            launch("first", "relative");
            assert_eq!(std::fs::read(path).expect("preserved"), b"file");
            std::fs::remove_file(path).expect("unblock");
        }
        launch("first", "relative");
        assert!(app.is_dir());
        launch("second", "");
        std::fs::remove_dir_all(home).expect("clean up");
    }

    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    #[test]
    fn user_and_cache_dirs_exist_and_differ() {
        const FIXTURE: &str = "SAPPHIRE_TEST_DIRS_ORG";
        if let Ok(org) = std::env::var(FIXTURE) {
            // AppMetadata has process-lifetime names. Each child has its own app under the same org.
            let metadata = AppMetadata {
                name: format!("App {}", std::process::id()).leak(),
                organization: org.leak(),
                identifier: "dev.sapphire.dirs_test",
                version: "0.0.0",
            };
            let cache = cache_dir(&metadata).expect("cache dir");
            assert!(cache.ends_with(Path::new(metadata.organization).join(metadata.name)));
            // Windows asks SHGetFolderPathW for the roaming profile, ignoring APPDATA.
            // Give its preference path an organization unique to this child so it can
            // remove it without racing its sibling.
            #[cfg(windows)]
            let metadata = AppMetadata {
                organization: format!("{} {}", metadata.organization, std::process::id()).leak(),
                ..metadata
            };
            let user = user_dir(&metadata).expect("user dir");
            assert!(user.ends_with(Path::new(metadata.organization).join(metadata.name)));
            assert_ne!(user, cache);
            for dir in [&user, &cache] {
                assert!(dir.is_dir());
                std::fs::remove_dir(dir).expect("remove this app only");
            }
            #[cfg(windows)]
            let _ = std::fs::remove_dir(user.parent().expect("per-app directory"));
            return;
        }

        let org = format!("Sapphire Test {}", std::process::id());
        let home = std::env::temp_dir().join(&org);
        std::fs::create_dir(&home).expect("private test home");
        let caches = if cfg!(target_os = "macos") { home.join("Library/Caches") } else { home.join("cache") };
        let sibling = caches.join(&org).join("Another app");
        std::fs::create_dir_all(&sibling).expect("sibling");
        let launch = || {
            std::process::Command::new(std::env::current_exe().expect("test program"))
                .args(["--exact", "dirs::tests::user_and_cache_dirs_exist_and_differ"])
                .env("HOME", &home)
                .env("CFFIXED_USER_HOME", &home)
                .env("XDG_DATA_HOME", home.join("data"))
                .env("XDG_CACHE_HOME", &caches)
                .env("LOCALAPPDATA", &caches)
                .env("APPDATA", home.join("data"))
                .env(FIXTURE, &org)
                .stdout(std::process::Stdio::piped())
                .spawn()
                .expect("launch")
        };
        for child in [launch(), launch()] {
            check_probe(child.wait_with_output().expect("wait"));
        }
        assert!(sibling.is_dir());
        std::fs::remove_dir_all(home).expect("remove private fixture");
    }
}
