//! M6's settings beside M7's (M7 ED13): M7 starts from them once and never writes, repairs or makes them, whatever
//! state they're in, over launches that change a setting between them.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use game_flow::kept::{Kept, OWN_DIR, PLAYER_SETTINGS};
use game_ui::menus::PlayerSettings;
use sapphire_platform::durable_replace;
use sapphire_save::SettingsFile;

/// A player's directory of its own, gone with the test.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("game-flow-m6-settings-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a directory");
        Self(dir)
    }

    /// Everything M6 has here: each file outside M7's directory, with its bytes and when it was written.
    fn m6(&self) -> BTreeMap<String, (Vec<u8>, std::time::SystemTime)> {
        let entries = std::fs::read_dir(&self.0).expect("listed").map(|entry| entry.expect("an entry"));
        entries
            .filter(|entry| entry.file_name() != OWN_DIR)
            .map(|entry| {
                let written = entry.metadata().expect("its metadata").modified().expect("a time");
                let bytes = std::fs::read(entry.path()).expect("a file");
                (entry.file_name().into_string().expect("a name"), (bytes, written))
            })
            .collect()
    }

    /// A launch that finds its settings, changes them with `change` if it's given, and quits.
    fn launch(&self, change: Option<fn(&mut PlayerSettings)>) -> PlayerSettings {
        let (mut kept, mut chosen) = load(&self.0);
        let found = chosen.clone();
        if let Some(change) = change {
            change(&mut chosen);
            kept.keep(&chosen);
        }
        kept.finish_with(&chosen);
        assert_eq!(kept.stats().failed, 0);
        found
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn load(user_dir: &Path) -> (Kept<SettingsFile<PlayerSettings>>, PlayerSettings) {
    Kept::load_settings(user_dir, PLAYER_SETTINGS, durable_replace)
}

/// A Japanese player's file at `version`, with `sound` as its text has it.
fn m6_file(version: u32, sound: &str) -> String {
    format!(
        r#"(
    type: "sapphire::game_ui::PlayerSettings",
    version: {version},
    data: (
        language: "ja",
        sound: {sound},
        mono: true,
    ),
)
"#
    )
}

/// The first launch takes M6's over and the second finds what the first left, with M6's file gone from both.
#[test]
fn m6s_settings_carry_over_once_and_stay_byte_for_byte() {
    let version = <PlayerSettings as sapphire_reflect::Versioned>::VERSION;
    let whole = m6_file(version, "70");
    let cut = whole.replace("    ),\n)\n", "");
    assert_ne!(cut, whole);
    // What M6 would copy aside and rewrite: a line that won't parse, a file cut short, and a build newer than it.
    for (name, text, sound) in [
        ("valid", whole.clone(), 70),
        ("malformed", m6_file(version, "loud"), PlayerSettings::default().sound),
        ("cut", cut, 70),
        ("newer", m6_file(version + 1, "70").replace("mono", "aura: (glow: 2),\n        mono"), 70),
    ] {
        let dir = Dir::new(name);
        std::fs::write(dir.0.join("settings.ron"), &text).expect("M6's settings");
        let before = dir.m6();
        let first = dir.launch(None);
        assert_eq!((first.sound, first.mono), (sound, true), "{name}");
        assert_eq!(first.locale().text, "ja", "{name}");
        assert_eq!(
            dir.launch(Some(|settings| settings.sound = 20)),
            first,
            "{name}: kept as it was taken over"
        );
        let changed = dir.launch(None);
        assert_eq!((changed.sound, changed.mono), (20, true), "{name}");
        assert_eq!(dir.m6(), before, "{name}: M6's file, its bytes and its time");
        assert_eq!(before.len(), 1, "{name}: and nothing beside it");

        // M6 changes its own afterwards. They're two games' settings by now.
        std::fs::write(dir.0.join("settings.ron"), m6_file(version, "50")).expect("M6's settings");
        assert_eq!(dir.launch(None), changed, "{name}");
    }
}

/// With no M6 file there's none afterwards, and one M6 leaves before the player has chosen anything still counts.
#[test]
fn no_m6_settings_are_made() {
    let dir = Dir::new("none");
    assert_eq!(dir.launch(None), PlayerSettings::default());
    assert!(dir.m6().is_empty());
    assert_eq!(std::fs::read_dir(dir.0.join(OWN_DIR)).expect("M7's own").count(), 0, "nothing chosen yet");

    let version = <PlayerSettings as sapphire_reflect::Versioned>::VERSION;
    std::fs::write(dir.0.join("settings.ron"), m6_file(version, "70")).expect("M6's settings");
    assert_eq!(dir.launch(None).sound, 70);

    let dir = Dir::new("none-changed");
    dir.launch(Some(|settings| settings.sound = 20));
    assert_eq!(dir.launch(None).sound, 20);
    assert!(dir.m6().is_empty(), "a change is M7's alone");
}

/// M6's settings the disk won't give are left for the next launch, not taken for none.
#[test]
fn settings_that_cant_be_read_are_asked_for_again() {
    let dir = Dir::new("unreadable");
    let path = dir.0.join("settings.ron");
    std::fs::create_dir(&path).expect("a directory where the file goes");
    assert_eq!(dir.launch(None), PlayerSettings::default());
    std::fs::remove_dir(&path).expect("nothing was put in it");
    let version = <PlayerSettings as sapphire_reflect::Versioned>::VERSION;
    std::fs::write(&path, m6_file(version, "70")).expect("M6's settings");
    assert_eq!(dir.launch(None).sound, 70);
}
