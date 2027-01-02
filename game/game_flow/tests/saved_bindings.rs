//! The player's remapped bindings on disk (M4 A4): they survive a restart, laid over the game's document, and
//! a broken one costs the player that binding, with a log line, never the game or the rest of their settings.

use std::path::PathBuf;

use game_ui::menus::{HeldAction, HoldMode, PlayerSettings, Setting};
use sapphire_controls::{RemapDevice, Remapped, default_bindings};
use sapphire_input::{InputBindings, InputMap, Key, PadButton, Source};
use sapphire_platform::durable_replace;
use sapphire_save::{SettingsFile, SettingsOutcome};

/// A directory of its own, gone with the test.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("game-flow-bindings-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a directory");
        Self(dir)
    }

    fn file(&self) -> SettingsFile<PlayerSettings> {
        SettingsFile::new(&self.0, "settings", durable_replace)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// What `binding` reads in `bindings`, which must compile.
fn source_of(bindings: &InputBindings, binding: &str) -> Source {
    InputMap::new(bindings.clone()).expect("they compile");
    sapphire_controls::source_of(bindings, binding).expect(binding).clone()
}

#[test]
fn remapped_bindings_survive_a_restart_over_the_games_document() {
    let dir = Dir::new("restart");
    let file = dir.file();
    let remapped = vec![Remapped { binding: "dodge.keyboard".to_owned(), source: Source::Key(Key::Space) }];
    let settings = PlayerSettings { remapped, ..PlayerSettings::default() };
    file.write(&file.snapshot(&settings).expect("a snapshot")).expect("written");

    let loaded = file.load();
    assert!(matches!(loaded.outcome, SettingsOutcome::Read), "{:?}", loaded.outcome);
    assert_eq!(loaded.value, settings);
    let map = loaded.value.bindings_over(&default_bindings().unwrap());
    assert_eq!(source_of(&map, "dodge.keyboard"), Source::Key(Key::Space));
    assert_eq!(source_of(&map, "jump.keyboard"), Source::Key(Key::LeftShift));
    assert_eq!(
        source_of(&map, "dodge.gamepad"),
        Source::Pad(PadButton::South),
        "the rest as the game has it"
    );
}

#[test]
fn a_broken_saved_binding_is_dropped_and_the_rest_stay() {
    // One the build can't read at all: the bindings go back to the game's, and the rest of the file stays.
    let dir = Dir::new("broken");
    let file = dir.file();
    let remapped =
        vec![Remapped { binding: "light.gamepad".to_owned(), source: Source::Pad(PadButton::North) }];
    let settings = PlayerSettings { language: "ja".to_owned(), remapped, ..PlayerSettings::default() };
    file.write(&file.snapshot(&settings).expect("a snapshot")).expect("written");
    let text = std::fs::read_to_string(file.path()).expect("read");
    assert!(text.contains("Pad(North)"), "{text}");
    std::fs::write(file.path(), text.replace("Pad(North)", "Pad(Thirteenth)")).expect("edited");
    let loaded = file.load();
    let SettingsOutcome::Repaired { dropped, .. } = &loaded.outcome else { panic!("{:?}", loaded.outcome) };
    assert_eq!(dropped, &["remapped".to_owned()]);
    assert_eq!(loaded.value.language, "ja", "the rest of the settings stay");
    assert_eq!(loaded.value.remapped, []);

    // One that reads but names what the game's document hasn't, or a press its device can't make: that
    // binding alone is dropped, and the rest still apply.
    let base = default_bindings().unwrap();
    let saved = PlayerSettings {
        remapped: vec![
            Remapped { binding: "fly.gamepad".to_owned(), source: Source::Pad(PadButton::North) },
            Remapped { binding: "light.keyboard".to_owned(), source: Source::Pad(PadButton::North) },
            Remapped { binding: "jump.keyboard".to_owned(), source: Source::Key(Key::F) },
        ],
        ..PlayerSettings::default()
    };
    let map = saved.bindings_over(&base);
    assert_eq!(source_of(&map, "light.keyboard"), Source::Key(Key::J));
    assert_eq!(source_of(&map, "jump.keyboard"), Source::Key(Key::F));
}

/// A launch that can't read the settings shows the game's own bindings. What the player remaps, resets and steps
/// there is all that changes: the bindings and the rows they had and didn't touch are still theirs at the next one.
#[test]
fn a_launch_that_cant_read_the_bindings_changes_only_the_ones_it_remaps() {
    let dir = Dir::new("unread");
    let base = default_bindings().unwrap();
    let remap = |binding: &str, source| Remapped { binding: binding.to_owned(), source };
    let jump = remap("jump.keyboard", Source::Key(Key::F));
    let dodge = remap("dodge.keyboard", Source::Key(Key::Space));
    let mut theirs = PlayerSettings {
        remapped: vec![jump.clone(), remap("light.gamepad", Source::Pad(PadButton::North)), dodge.clone()],
        ..PlayerSettings::default()
    };
    theirs.holds.heavy = HoldMode::Toggle;
    theirs.subtitles.speakers = !theirs.subtitles.speakers;

    let file = dir.file();
    std::fs::create_dir(file.path()).expect("held");
    let loaded = file.load();
    assert!(matches!(loaded.outcome, SettingsOutcome::Unreadable(_)), "{:?}", loaded.outcome);
    std::fs::remove_dir(file.path()).expect("let go");
    let text = sapphire_serialize::to_ron(&theirs).expect("written out");
    std::fs::write(file.path(), text).expect("the player's settings");

    let mut chosen = loaded.value;
    let light = Source::Pad(PadButton::DpadUp);
    sapphire_controls::set(&mut chosen.remapped, &base, "light.gamepad", light);
    sapphire_controls::set(&mut chosen.remapped, &base, "skill.keyboard", Source::Key(Key::X));
    file.write(&file.snapshot(&chosen).expect("a snapshot")).expect("written");
    sapphire_controls::reset(&mut chosen.remapped, RemapDevice::Gamepad);
    chosen.step(Setting::Hold(HeldAction::Light));
    chosen.step(Setting::SubtitleSize);
    file.write(&file.snapshot(&chosen).expect("a snapshot")).expect("written");

    theirs.remapped = vec![jump, dodge, remap("skill.keyboard", Source::Key(Key::X))];
    theirs.holds.light = chosen.holds.light;
    theirs.subtitles.size = chosen.subtitles.size;
    assert_eq!(dir.file().load().value, theirs);
}

#[test]
fn numeric_keys_cannot_steal_reserved_controls_or_invalidate_other_remaps() {
    let file_dir = Dir::new("hid");
    let file = file_dir.file();
    for code in [Key::Escape.scancode().0, 282, 512] {
        let saved = PlayerSettings {
            remapped: vec![
                Remapped {
                    binding: "jump.keyboard".to_owned(),
                    source: Source::Key(Key::Hid(Key::F.scancode().0)),
                },
                Remapped { binding: "light.keyboard".to_owned(), source: Source::Key(Key::Hid(code)) },
            ],
            ..PlayerSettings::default()
        };
        file.write(&file.snapshot(&saved).unwrap()).unwrap();
        let loaded = file.load();
        assert_eq!(loaded.value, saved);
        let map = loaded.value.bindings_over(&default_bindings().unwrap());
        assert_eq!(source_of(&map, "light.keyboard"), Source::Key(Key::J));
        assert_eq!(source_of(&map, "jump.keyboard"), Source::Key(Key::F));
    }
}
