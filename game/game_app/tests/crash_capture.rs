//! The game's executable, asked to crash (M7 ED13): built with `crash-capture` it does, and leaves what it says it
//! leaves; built without, it knows no such option and keeps nothing.
#![cfg(not(any(target_os = "android", target_os = "ios")))]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A player's folders for one launch, away from the real ones, removed afterwards.
struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Self {
        let home = std::env::temp_dir().join(format!("game_crash_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        Self(home)
    }

    fn launch(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_game_app"))
            .args(args)
            .current_dir(&self.0)
            .env("HOME", &self.0)
            .env("CFFIXED_USER_HOME", &self.0)
            .env("XDG_DATA_HOME", self.0.join("data"))
            .env("XDG_CACHE_HOME", self.0.join("cache"))
            .env("LOCALAPPDATA", self.0.join("cache"))
            .env("APPDATA", self.0.join("data"))
            .output()
            .unwrap()
    }

    /// The names of what any `crashes/` under it holds, or `None` if it has none.
    fn crashes(&self) -> Option<Vec<String>> {
        fn find(dir: &Path) -> Option<PathBuf> {
            std::fs::read_dir(dir)
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .filter(|path| path.is_dir())
                .find_map(|path| if path.ends_with("crashes") { Some(path) } else { find(&path) })
        }
        let names = std::fs::read_dir(find(&self.0)?).unwrap();
        Some(names.map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).collect())
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(feature = "crash-capture")]
#[test]
fn a_forced_crash_leaves_its_report() {
    for (kind, report) in [("panic", ".txt"), ("fault", ".dmp")] {
        let home = Home::new(kind);
        let output = home.launch(&["--crash", kind]);
        let said = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "--crash {kind} ended well: {said}");
        let kept = home.crashes().unwrap_or_default();
        assert!(kept.iter().any(|name| name.ends_with(report)), "--crash {kind} left {kept:?}: {said}");
    }
}

/// `--capture` keeps it off the screen, and its arguments are read before anything is drawn.
#[cfg(not(feature = "crash-capture"))]
#[test]
fn a_build_without_crash_capture_knows_no_forced_crash() {
    let home = Home::new("none");
    for kind in ["panic", "fault"] {
        let output = home.launch(&["--capture", "frame.png", "--crash", kind]);
        let said = [&output.stderr[..], &output.stdout].concat();
        let said = String::from_utf8_lossy(&said);
        assert!(!output.status.success(), "--crash {kind} ended well: {said}");
        assert!(said.contains("unknown argument \"--crash\""), "{said}");
    }
    // Relaunched as the monitor would be, it's the game with an argument it doesn't know.
    let output = home.launch(&["--sapphire-crash-monitor", "--capture", "frame.png"]);
    let said = [&output.stderr[..], &output.stdout].concat();
    let said = String::from_utf8_lossy(&said);
    assert!(said.contains("unknown argument"), "{said}");
    assert_eq!(home.crashes(), None);
}
