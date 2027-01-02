use bevy_reflect::TypePath;
use sapphire_platform::durable_replace;
use sapphire_reflect::{Decoder, VersionError, decode_versioned};
use serde::Deserialize;

use super::*;
use crate::test_support::{Fault, Step, TestDir, died, faulty_replace};

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
enum Window {
    #[default]
    Fullscreen,
    Sized(u32, u32),
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Keys {
    jump: String,
    dodge: String,
}

#[derive(Debug, Clone, PartialEq, TypePath, Serialize, Deserialize)]
#[type_path = "sapphire::save_test"]
#[serde(default)]
struct Options {
    volume: f32,
    language: String,
    window: Window,
    keys: Keys,
    subtitles: Option<String>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            volume: 1.0,
            language: "en".to_owned(),
            window: Window::Fullscreen,
            keys: Keys { jump: "Space".to_owned(), dodge: "Shift".to_owned() },
            subtitles: None,
        }
    }
}

impl Versioned for Options {
    const VERSION: u32 = 2;

    fn upgrade<D: Decoder>(version: u32, data: D) -> Result<Self, VersionError<D::Error>> {
        decode_versioned::<OptionsV1, D>(version, data)
            .map(|old| Options { volume: f32::from(old.loudness) / 100.0, ..Options::default() })
    }
}

#[derive(Deserialize)]
struct OptionsV1 {
    loudness: u8,
}

impl Versioned for OptionsV1 {
    const VERSION: u32 = 1;
}

/// A type that names every field it needs and refuses what it doesn't know.
#[derive(Debug, PartialEq, TypePath, Serialize, Deserialize)]
#[type_path = "sapphire::save_test"]
#[serde(deny_unknown_fields)]
struct Strict {
    a: u32,
    b: u32,
}

impl Default for Strict {
    fn default() -> Self {
        Self { a: 1, b: 2 }
    }
}

impl Versioned for Strict {
    const VERSION: u32 = 1;
}

fn played() -> Options {
    Options {
        volume: 0.25,
        language: "ja".to_owned(),
        window: Window::Sized(1280, 720),
        keys: Keys { jump: "J".to_owned(), dodge: "K".to_owned() },
        subtitles: Some("large".to_owned()),
    }
}

fn file(dir: &TestDir) -> SettingsFile<Options> {
    SettingsFile::new(dir.path(), "settings", durable_replace)
}

/// The player's file on disk, with `edit` made to its text.
fn edited(file: &SettingsFile<Options>, edit: impl FnOnce(&str) -> String) -> String {
    file.write(&file.snapshot(&played()).expect("snapshot")).expect("write");
    let text = edit(&fs::read_to_string(file.path()).expect("read"));
    fs::write(file.path(), &text).expect("edit");
    text
}

/// Loads a file that needs repair: the original must be kept aside, and the file left clean.
fn repaired(dir: &TestDir, file: &SettingsFile<Options>, original: &[u8]) -> (Options, Vec<String>) {
    let loaded = file.load();
    let SettingsOutcome::Repaired { kept_aside, dropped, error } = loaded.outcome else {
        panic!("{:?}", loaded.outcome)
    };
    assert!(!error.is_empty());
    let aside = kept_aside.expect("kept aside");
    assert!(aside.starts_with(dir.path()));
    assert_eq!(fs::read(&aside).expect("read the copy"), original);
    // Never stuck on it: the next launch reads the repaired file, with no second copy.
    let again = file.load();
    assert!(matches!(again.outcome, SettingsOutcome::Read), "{:?}", again.outcome);
    assert_eq!(again.value, loaded.value);
    (loaded.value, dropped)
}

#[test]
fn no_file_gives_the_defaults_and_writes_nothing() {
    let dir = TestDir::new("settings_missing");
    let loaded = file(&dir).load();
    assert!(matches!(loaded.outcome, SettingsOutcome::Missing));
    assert_eq!(loaded.value, Options::default());
    assert!(dir.listing().is_empty());
}

/// Another version's file: whole, older, newer, cut short or not text at all, it gives what a load would and
/// stays as it was, with nothing beside it.
#[test]
fn a_read_only_read_changes_nothing() {
    let dir = TestDir::new("settings_read_only");
    let file = file(&dir);
    let whole = edited(&file, str::to_owned);
    fs::remove_file(dir.path().join("settings.lock")).expect("the write's lock");
    let newer = whole.replace("version: 2", "version: 9").replace("data: (", "data: (\n        shine: 3,");
    assert_ne!(newer, whole);
    let cut = whole[..whole.find("keys").expect("its third field")].to_owned();
    let older = "(type: \"sapphire::save_test::Options\", version: 1, data: (loudness: 40))".to_owned();
    let mut garbled = whole.clone().into_bytes();
    garbled[whole.find("ja").expect("the language")] = 0xff;
    for (name, bytes) in [
        ("whole", whole.into_bytes()),
        ("older", older.into_bytes()),
        ("newer", newer.into_bytes()),
        ("cut", cut.into_bytes()),
        ("garbled", garbled),
        ("empty", Vec::new()),
    ] {
        fs::write(file.path(), &bytes).expect("their file");
        let read = SettingsFile::<Options>::read_only(file.path());
        assert_eq!(fs::read(file.path()).expect("their file"), bytes, "{name}");
        assert_eq!(dir.listing(), ["settings.ron"], "{name}");
        let salvaged = matches!(read.outcome, SettingsOutcome::Salvaged { .. });
        assert_eq!(salvaged, !matches!(name, "whole" | "older"), "{name}: {:?}", read.outcome);

        let copy = TestDir::new("settings_read_only_copy");
        fs::write(copy.path().join("settings.ron"), &bytes).expect("a copy");
        assert_eq!(
            read.value,
            SettingsFile::<Options>::new(copy.path(), "settings", durable_replace).load().value
        );
    }
    fs::remove_file(file.path()).expect("their file");
    let read = SettingsFile::<Options>::read_only(file.path());
    assert!(matches!(read.outcome, SettingsOutcome::Missing));
    assert_eq!((read.value, dir.listing().len()), (Options::default(), 0));
}

#[test]
fn settings_round_trip_as_readable_ron() {
    let dir = TestDir::new("settings_round");
    let file = file(&dir);
    let snapshot = file.snapshot(&played()).expect("snapshot");
    file.write(&snapshot).expect("write");
    let text = fs::read_to_string(file.path()).expect("read");
    assert_eq!(text.as_bytes(), snapshot.as_bytes());
    assert!(text.contains("volume: 0.25"), "{text}");
    assert!(text.contains("type: \"sapphire::save_test::Options\""), "{text}");
    let loaded = file.load();
    assert!(matches!(loaded.outcome, SettingsOutcome::Read));
    assert_eq!(loaded.value, played());
    assert_eq!(dir.listing(), ["settings.lock", "settings.ron"]);
}

#[test]
fn a_field_this_version_doesnt_know_is_ignored_and_gone_at_the_next_write() {
    let dir = TestDir::new("settings_unknown");
    let file = file(&dir);
    edited(&file, |text| text.replace("volume:", "from_a_later_build: (1, 2),\n        volume:"));
    let loaded = file.load();
    assert!(matches!(loaded.outcome, SettingsOutcome::Read), "{:?}", loaded.outcome);
    assert_eq!(loaded.value, played());
    file.write(&file.snapshot(&loaded.value).expect("snapshot")).expect("write");
    assert!(!fs::read_to_string(file.path()).expect("read").contains("from_a_later_build"));
}

#[test]
fn a_field_this_file_lacks_takes_its_default() {
    let dir = TestDir::new("settings_lacks");
    let file = file(&dir);
    edited(&file, |text| text.replace("        volume: 0.25,\n", ""));
    let loaded = file.load();
    assert!(matches!(loaded.outcome, SettingsOutcome::Read), "{:?}", loaded.outcome);
    assert_eq!(loaded.value, Options { volume: 1.0, ..played() });
}

#[test]
fn an_older_version_upgrades_with_no_repair() {
    let dir = TestDir::new("settings_old");
    let file = file(&dir);
    let text = "(type: \"sapphire::save_test::Options\", version: 1, data: (loudness: 50))";
    fs::write(file.path(), text).expect("write");
    let loaded = file.load();
    assert!(matches!(loaded.outcome, SettingsOutcome::Read), "{:?}", loaded.outcome);
    assert_eq!(loaded.value.volume, 0.5);
}

#[test]
fn one_wrong_value_costs_only_that_field() {
    let dir = TestDir::new("settings_value");
    let file = file(&dir);
    let text = edited(&file, |text| text.replace("volume: 0.25", "volume: \"loud\""));
    let (value, dropped) = repaired(&dir, &file, text.as_bytes());
    assert_eq!(value, Options { volume: 1.0, ..played() });
    assert_eq!(dropped, ["volume"]);
}

#[test]
fn one_line_of_junk_costs_nothing() {
    let dir = TestDir::new("settings_junk");
    let file = file(&dir);
    let text = edited(&file, |text| text.replace("volume:", "%% oops\n        volume:"));
    let (value, dropped) = repaired(&dir, &file, text.as_bytes());
    assert_eq!(value, played());
    assert!(dropped.is_empty(), "{dropped:?}");
}

#[test]
fn a_missing_comma_costs_nothing() {
    let dir = TestDir::new("settings_comma");
    let file = file(&dir);
    let text = edited(&file, |text| text.replace("volume: 0.25,", "volume: 0.25"));
    let (value, dropped) = repaired(&dir, &file, text.as_bytes());
    assert_eq!(value, played());
    assert!(dropped.is_empty(), "{dropped:?}");
}

#[test]
fn repair_keeps_flat_nested_values_and_quoted_field_names() {
    let dir = TestDir::new("settings_flat");
    let file = file(&dir);
    for version in [2, 9] {
        let text = format!(
            r#"(type: "sapphire::save_test::Options", version: {version}, data: (
volume: 0.25 language: "ja
volume: 0.75",
keys: (
jump: "J",
dodge: "K",
),
window: bad,
))"#
        );
        fs::write(file.path(), &text).unwrap();
        let (value, dropped) = repaired(&dir, &file, text.as_bytes());
        assert_eq!(value.language, "ja\nvolume: 0.75");
        assert_eq!(value.volume, 0.25);
        assert_eq!(value.keys, played().keys);
        assert_eq!(dropped, ["window"]);
    }
}

#[test]
fn a_bracket_left_open_costs_only_its_field() {
    let dir = TestDir::new("settings_open");
    let file = file(&dir);
    let text = edited(&file, |text| text.replace("Sized(1280, 720)", "Sized(1280, 720"));
    let (value, dropped) = repaired(&dir, &file, text.as_bytes());
    assert_eq!(value, Options { window: Window::Fullscreen, ..played() });
    assert_eq!(dropped, ["window"]);
}

#[test]
fn a_damaged_nested_struct_costs_only_its_own_field() {
    let dir = TestDir::new("settings_nested");
    let file = file(&dir);
    let text = edited(&file, |text| text.replace("jump: \"J\"", "jump: 12"));
    let (value, dropped) = repaired(&dir, &file, text.as_bytes());
    assert_eq!(value, Options { keys: Options::default().keys, ..played() });
    assert_eq!(dropped, ["keys"]);
}

#[test]
fn a_file_cut_short_keeps_what_came_before_the_cut() {
    let dir = TestDir::new("settings_cut");
    let file = file(&dir);
    let text = edited(&file, |text| {
        let cut = text.find("window").expect("the field");
        text[..cut].to_owned()
    });
    let (value, _) = repaired(&dir, &file, text.as_bytes());
    assert_eq!(value, Options { volume: 0.25, language: "ja".to_owned(), ..Options::default() });
}

#[test]
fn invalid_utf8_in_a_quoted_value_needs_a_backup() {
    let dir = TestDir::new("settings_utf8");
    let file = file(&dir);
    let text = edited(&file, |text| text.replace("\"ja\"", "\"日本語\""));
    let loaded = file.load();
    assert_eq!(loaded.value.language, "日本語");
    assert!(matches!(loaded.outcome, SettingsOutcome::Read));
    let mut bytes = text.into_bytes();
    let at = bytes.windows(3).position(|word| word == "日".as_bytes()).unwrap();
    bytes[at] = 0xff;
    fs::write(file.path(), &bytes).unwrap();
    let (value, dropped) = repaired(&dir, &file, &bytes);
    assert!(value.language.ends_with("本語"));
    assert_eq!(value.volume, 0.25);
    assert!(dropped.is_empty());
}

#[test]
fn garbage_and_an_empty_file_give_the_defaults_and_arent_stuck() {
    for (name, bytes) in [("empty", &b""[..]), ("garbage", &[0xff, 0x00, 0xfe, 0x28, 0x0a, 0x29][..])] {
        let dir = TestDir::new(name);
        let file = file(&dir);
        fs::write(file.path(), bytes).expect("write");
        let (value, dropped) = repaired(&dir, &file, bytes);
        assert_eq!(value, Options::default());
        assert!(dropped.is_empty(), "{dropped:?}");
    }
}

#[test]
fn one_bad_field_in_a_newer_document_only_splits_its_own_group() {
    for count in [16, 256] {
        let mut text = String::from("volume: 0.25, window: bad,");
        for i in 0..count {
            text.push_str(&format!("future_{i}: {i},"));
        }
        text.push_str(r#"language: "ja""#);
        let mut parses = 0;
        let mut merged = Vec::new();
        let mut dropped = Vec::new();
        merge_fields(&mut merged, &salvage::data_entries(&text), &mut dropped, &mut |entries| {
            parses += 1;
            from_ron::<Options>(&document::<Options>(entries)).is_ok()
        });
        assert!(parses <= 20, "{parses} parses for {count} unknown fields");
        assert_eq!(dropped, ["window"]);
        let value = from_ron::<Options>(&document::<Options>(&merged)).unwrap();
        assert_eq!((value.volume, value.language.as_str()), (0.25, "ja"));
    }
    let (value, dropped) = salvage_fields::<Options>("volume: 0.25, volume: bad, volume: 0.5, volume: bad");
    assert_eq!(value.volume, 0.5);
    assert_eq!(dropped, ["volume", "volume"]);
}

#[test]
fn a_newer_version_keeps_what_it_can_and_is_kept_aside() {
    let dir = TestDir::new("settings_newer");
    let file = file(&dir);
    let text = edited(&file, |text| text.replace("version: 2", "version: 9"));
    let (value, _) = repaired(&dir, &file, text.as_bytes());
    assert_eq!(value, played());
}

#[test]
fn a_strict_type_loses_only_the_field_it_refuses_and_gets_what_it_lacks() {
    let dir = TestDir::new("settings_strict");
    let file = SettingsFile::<Strict>::new(dir.path(), "strict", durable_replace);
    let text = "(type: \"sapphire::save_test::Strict\", version: 1, data: (a: 5, extra: 1))";
    fs::write(file.path(), text).expect("write");
    let loaded = file.load();
    assert_eq!(loaded.value, Strict { a: 5, b: 2 });
    let SettingsOutcome::Repaired { dropped, .. } = loaded.outcome else { panic!("{:?}", loaded.outcome) };
    assert_eq!(dropped, ["extra"]);
}

#[test]
fn repairs_stack_up_only_as_far_as_the_limit() {
    let dir = TestDir::new("settings_limit");
    let file = file(&dir);
    for round in 0..crate::KEPT_ASIDE + 2 {
        fs::write(file.path(), format!("broken {round}")).expect("write");
        let _ = file.load();
    }
    let copies = dir.listing().iter().filter(|name| name.contains(".bad.")).count();
    assert_eq!(copies, crate::KEPT_ASIDE);
}

#[test]
fn a_repair_that_cant_write_still_gives_a_value_and_leaves_the_file() {
    let dir = TestDir::new("settings_nowrite");
    let file = SettingsFile::<Options>::new(dir.path(), "settings", |_: &Path, _: &[u8]| {
        Err(io::Error::other("the disk is full"))
    });
    fs::write(file.path(), "(data: (volume: 0.5, %%").expect("write");
    for _ in 0..2 {
        let loaded = file.load();
        assert_eq!(loaded.value.volume, 0.5);
        assert!(matches!(loaded.outcome, SettingsOutcome::Repaired { .. }));
        assert_eq!(fs::read_to_string(file.path()).expect("read"), "(data: (volume: 0.5, %%");
    }
}

#[test]
fn a_directory_in_the_files_place_is_unreadable_not_a_panic() {
    let dir = TestDir::new("settings_unreadable");
    let file = file(&dir);
    fs::create_dir(file.path()).expect("a directory");
    let loaded = file.load();
    assert!(matches!(loaded.outcome, SettingsOutcome::Unreadable(_)), "{:?}", loaded.outcome);
    assert_eq!(loaded.value, Options::default());
}

/// Puts a folder in the file's place, which no system reads as a file, and something in it to know it by.
fn hold(path: &Path) {
    fs::create_dir(path).expect("a folder in the file's place");
    fs::write(path.join("inside"), "theirs").expect("something in it");
}

/// Takes the folder away, and puts `text` there if the file is to be back.
fn let_go(path: &Path, text: Option<&str>) {
    fs::remove_dir_all(path).expect("the folder goes");
    if let Some(text) = text {
        fs::write(path, text).expect("the file is back");
    }
}

fn keep(file: &SettingsFile<Options>, value: &Options) -> io::Result<()> {
    file.write(&file.snapshot(value).expect("snapshot"))
}

/// A launch that finds the file held, and so goes on from the defaults.
fn unread_launch(dir: &TestDir) -> (SettingsFile<Options>, Options) {
    let file = file(dir);
    hold(file.path());
    let loaded = file.load();
    assert!(matches!(loaded.outcome, SettingsOutcome::Unreadable(_)), "{:?}", loaded.outcome);
    (file, loaded.value)
}

fn as_ron(value: &Options) -> String {
    to_ron(value).expect("written out")
}

/// The file can be read by the first write: what the player had stays but for what this launch changed, at
/// that write and at the later ones, which don't look at the file again. It's kept aside as it was.
#[test]
fn a_file_read_at_the_second_look_loses_only_what_the_launch_changed() {
    let dir = TestDir::new("unread_second");
    let (file, mut chosen) = unread_launch(&dir);
    let_go(file.path(), Some(&as_ron(&played())));
    chosen.volume = 0.5;
    // A game writes on a job, with a clone.
    keep(&file.clone(), &chosen).expect("written");
    let next = self::file(&dir).load();
    assert!(matches!(next.outcome, SettingsOutcome::Read), "{:?}", next.outcome);
    assert_eq!(next.value, Options { volume: 0.5, ..played() });

    fs::remove_file(file.path()).expect("gone meanwhile");
    chosen.keys.jump = "X".to_owned();
    keep(&file, &chosen).expect("written");
    // The other key stays the player's.
    let keys = Keys { jump: "X".to_owned(), ..played().keys };
    assert_eq!(self::file(&dir).load().value, Options { volume: 0.5, keys, ..played() });
    assert_eq!(dir.listing(), ["settings.lock", "settings.ron", "settings.ron.unread.1"]);
    let aside = dir.path().join("settings.ron.unread.1");
    assert_eq!(fs::read_to_string(aside).expect("kept aside"), as_ron(&played()));
}

/// Each launch that couldn't read the file keeps what it then finds, and the newest few stay.
#[test]
fn launch_after_launch_that_cant_read_the_file_keeps_the_newest_few() {
    let dir = TestDir::new("unread_launches");
    let damaged = dir.path().join("settings.ron.bad.1");
    fs::write(&damaged, "damaged").expect("an older, damaged copy");
    let mut text = as_ron(&played());
    for launch in 1..=crate::KEPT_UNREAD + 2 {
        let (file, chosen) = unread_launch(&dir);
        let_go(file.path(), Some(&text));
        keep(&file, &Options { volume: launch as f32 / 10.0, ..chosen }).expect("written");
        let aside = dir.path().join(format!("settings.ron.unread.{launch}"));
        assert_eq!(fs::read_to_string(aside).expect("kept aside"), text);
        text = fs::read_to_string(file.path()).expect("read");
        fs::remove_file(file.path()).expect("gone for the next launch to hold");
    }
    let copies = dir.listing().iter().filter(|name| name.contains(".unread.")).count();
    assert_eq!(copies, crate::KEPT_UNREAD);
    assert_eq!(fs::read_to_string(damaged).expect("untouched"), "damaged");
}

/// On a volume where a write's last step always fails, with the new file in its place, a launch's writes each fail.
/// They still lay its changes over what it found, and make one copy of that, not one each.
#[test]
fn writes_that_fail_with_the_file_in_place_keep_one_copy() {
    let dir = TestDir::new("unread_flush");
    let (file, mut chosen) = unread_launch(&dir);
    let_go(file.path(), Some(&as_ron(&played())));
    let failing = SettingsFile { replace: Arc::new(faulty_replace(Step::SyncDir, Fault::Fail)), ..file };
    for volume in [0.5, 0.75, 1.0] {
        chosen.volume = volume;
        keep(&failing, &chosen).expect_err("injected");
        assert_eq!(self::file(&dir).load().value, Options { volume, ..played() });
    }
    assert_eq!(dir.listing(), ["settings.lock", "settings.ron", "settings.ron.unread.1"]);
    let aside = dir.path().join("settings.ron.unread.1");
    assert_eq!(fs::read_to_string(aside).expect("kept aside"), as_ron(&played()));
}

/// The game's rows, by its names: a group's and the remapped bindings' each go over alone, one that the launch set and
/// took back included, which is what a reset does. What the launch never touched stays the player's.
#[test]
fn only_the_changed_rows_of_a_group_or_a_list_go_over() {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
    enum Hold {
        #[default]
        Hold,
        Toggle,
    }
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    enum Source {
        Key(u16),
        Pad(String),
    }
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    struct Remapped {
        binding: String,
        source: Source,
    }
    #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
    struct Subtitles {
        shown: bool,
        size: u8,
        background: u8,
        speakers: bool,
    }
    #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
    struct Holds {
        light: Hold,
        heavy: Hold,
        dodge: Hold,
    }
    #[derive(Clone, Debug, Default, PartialEq, TypePath, Serialize, Deserialize)]
    #[type_path = "sapphire::save_test"]
    struct Player {
        subtitles: Subtitles,
        holds: Holds,
        remapped: Vec<Remapped>,
    }
    impl Versioned for Player {
        const VERSION: u32 = 1;
    }
    let key = |binding: &str, key| Remapped { binding: binding.to_owned(), source: Source::Key(key) };
    let pad = |binding: &str, button: &str| Remapped {
        binding: binding.to_owned(),
        source: Source::Pad(button.to_owned()),
    };
    // A name can hold whatever a document's own marks are.
    let odd = key("odd/\"name\", (x: 1", 9);

    let dir = TestDir::new("unread_rows");
    let theirs = Player {
        subtitles: Subtitles { shown: true, size: 2, background: 1, speakers: true },
        holds: Holds { light: Hold::Hold, heavy: Hold::Toggle, dodge: Hold::Toggle },
        remapped: vec![
            key("jump.keyboard", 1),
            pad("light.gamepad", "North"),
            key("dodge.keyboard", 2),
            odd.clone(),
        ],
    };
    let file = SettingsFile::<Player>::new(dir.path(), "settings", durable_replace);
    hold(file.path());
    let mut chosen = file.load().value;
    let_go(file.path(), Some(&to_ron(&theirs).expect("written out")));
    let keep = |chosen: &Player| file.write(&file.snapshot(chosen).expect("snapshot")).expect("written");
    let kept = || SettingsFile::<Player>::new(dir.path(), "settings", durable_replace).load().value;

    chosen.subtitles.size = 1;
    chosen.holds.light = Hold::Toggle;
    chosen.remapped = vec![pad("light.gamepad", "West"), key("skill.keyboard", 3)];
    keep(&chosen);
    let mut expected = theirs;
    expected.subtitles.size = 1;
    expected.holds.light = Hold::Toggle;
    expected.remapped = vec![
        key("jump.keyboard", 1),
        key("dodge.keyboard", 2),
        odd,
        pad("light.gamepad", "West"),
        key("skill.keyboard", 3),
    ];
    assert_eq!(kept(), expected);

    // The pad's bindings go back to the game's, and the size to what it was.
    chosen.remapped.retain(|remapped| !remapped.binding.ends_with(".gamepad"));
    chosen.subtitles.size = 0;
    keep(&chosen);
    expected.remapped.retain(|remapped| !remapped.binding.ends_with(".gamepad"));
    expected.subtitles.size = 0;
    assert_eq!(kept(), expected);
}

/// A file from an older version is upgraded before the changes go over it.
#[test]
fn an_older_file_is_upgraded_under_the_changes() {
    let dir = TestDir::new("unread_older");
    let (file, chosen) = unread_launch(&dir);
    let older = "(type: \"sapphire::save_test::Options\", version: 1, data: (loudness: 50))";
    let_go(file.path(), Some(older));
    keep(&file, &Options { language: "ja".to_owned(), ..chosen }).expect("written");
    let expected = Options { volume: 0.5, language: "ja".to_owned(), ..Options::default() };
    assert_eq!(self::file(&dir).load().value, expected);
}

/// The player turned the volume down and up again before anything was written: they want it up, whatever the
/// file says.
#[test]
fn a_field_put_back_to_its_default_is_still_changed() {
    let dir = TestDir::new("unread_put_back");
    let (file, chosen) = unread_launch(&dir);
    let_go(file.path(), Some(&as_ron(&played())));
    let _overtaken = file.snapshot(&Options { volume: 0.5, ..chosen.clone() }).expect("snapshot");
    keep(&file, &chosen).expect("written");
    assert_eq!(self::file(&dir).load().value, Options { volume: 1.0, ..played() });
}

/// A snapshot made before a field was changed doesn't put that field's default over the player's.
#[test]
fn a_write_lays_over_what_was_changed_by_its_snapshot() {
    let dir = TestDir::new("unread_earlier");
    let (file, chosen) = unread_launch(&dir);
    let_go(file.path(), Some(&as_ron(&played())));
    let earlier = file.snapshot(&Options { volume: 0.5, ..chosen.clone() }).expect("snapshot");
    let later = file.snapshot(&Options { language: "fr".to_owned(), ..chosen }).expect("snapshot");
    file.write(&earlier).expect("written");
    assert_eq!(self::file(&dir).load().value, Options { volume: 0.5, ..played() });
    file.write(&later).expect("written");
    let expected = Options { volume: 1.0, language: "fr".to_owned(), ..played() };
    assert_eq!(self::file(&dir).load().value, expected);
}

/// What can never be read doesn't keep a player from keeping settings, and is still there.
#[test]
fn a_file_still_unreadable_is_moved_aside_whole() {
    let dir = TestDir::new("unread_still");
    let (file, mut chosen) = unread_launch(&dir);
    for volume in [0.5, 0.75] {
        chosen.volume = volume;
        keep(&file, &chosen).expect("written");
        assert_eq!(self::file(&dir).load().value, chosen);
        assert_eq!(dir.listing(), ["settings.lock", "settings.ron", "settings.ron.unread.1"]);
    }
    let inside = fs::read_to_string(dir.path().join("settings.ron.unread.1/inside")).expect("what was there");
    assert_eq!(inside, "theirs");
}

/// Nothing is written over a file that can't be read or moved, and the next write tries again.
#[test]
fn a_file_that_cant_be_moved_aside_fails_the_write_and_stays() {
    let dir = TestDir::new("unread_stuck");
    let (file, mut chosen) = unread_launch(&dir);
    // With no number left, there's no place to move it to.
    let last = dir.path().join(format!("settings.ron.unread.{}", u64::MAX));
    fs::write(&last, "the last number").expect("an old copy");
    let over_it = |_: &Path, _: &[u8]| panic!("written over what couldn't be read");
    let stuck = SettingsFile { replace: Arc::new(over_it), ..file.clone() };
    chosen.volume = 0.5;
    for _ in 0..2 {
        keep(&stuck, &chosen).expect_err("it stands in the way");
        assert_eq!(fs::read_to_string(file.path().join("inside")).expect("it stays"), "theirs");
    }
    let_go(file.path(), Some(&as_ron(&played())));
    keep(&file, &chosen).expect("written");
    assert_eq!(self::file(&dir).load().value, Options { volume: 0.5, ..played() });
    assert_eq!(fs::read_to_string(last).expect("untouched"), "the last number");
}

/// What a damaged file still holds isn't taken for this launch's changes, and its bytes are kept as a load
/// keeps them.
#[test]
fn a_file_damaged_at_the_second_look_is_repaired_under_the_changes() {
    let dir = TestDir::new("unread_damaged");
    let (file, mut chosen) = unread_launch(&dir);
    let damaged = as_ron(&played()).replace("Sized(1280, 720)", "Sized(1280, tall)");
    let_go(file.path(), Some(&damaged));
    chosen.volume = 0.5;
    keep(&file, &chosen).expect("written");
    let mut expected = Options { volume: 0.5, window: Window::Fullscreen, ..played() };
    assert_eq!(self::file(&dir).load().value, expected);
    let aside = dir.path().join("settings.ron.bad.1");
    assert_eq!(fs::read_to_string(aside).expect("kept aside"), damaged);
    assert_eq!(dir.listing().len(), 3, "once: {:?}", dir.listing());

    chosen.subtitles = Some("small".to_owned());
    expected.subtitles.clone_from(&chosen.subtitles);
    keep(&file, &chosen).expect("written");
    assert_eq!(self::file(&dir).load().value, expected);
}

#[test]
fn a_file_gone_at_the_second_look_is_made_from_what_there_is() {
    let dir = TestDir::new("unread_gone");
    let (file, mut chosen) = unread_launch(&dir);
    let_go(file.path(), None);
    chosen.volume = 0.5;
    let snapshot = file.snapshot(&chosen).expect("snapshot");
    file.write(&snapshot).expect("written");
    assert_eq!(fs::read(file.path()).expect("made"), snapshot.as_bytes());
    assert_eq!(dir.listing(), ["settings.lock", "settings.ron"]);
}

/// Another copy of the game could read the file and has changed it since: both copies' changes stay. Two that
/// couldn't don't undo each other either.
#[test]
fn an_unread_launch_keeps_what_another_copy_of_the_game_wrote() {
    let dir = TestDir::new("unread_two");
    let (first, mut firsts) = unread_launch(&dir);
    let second = file(&dir);
    let mut seconds = second.load().value;
    let_go(first.path(), Some(&as_ron(&played())));
    let third = file(&dir);
    keep(&third, &Options { language: "fr".to_owned(), ..third.load().value }).expect("written");
    firsts.volume = 0.5;
    keep(&first, &firsts).expect("written");
    seconds.subtitles = Some("small".to_owned());
    keep(&second, &seconds).expect("written");
    let expected =
        Options { volume: 0.5, language: "fr".to_owned(), subtitles: Some("small".to_owned()), ..played() };
    assert_eq!(file(&dir).load().value, expected);
}

/// A launch that read its file after all, at a later try, writes as any does.
#[test]
fn a_load_that_reads_ends_the_second_look() {
    let dir = TestDir::new("unread_ended");
    let (file, _) = unread_launch(&dir);
    let_go(file.path(), Some(&as_ron(&played())));
    let mut chosen = file.load().value;
    assert_eq!(chosen, played());
    chosen.volume = Options::default().volume;
    keep(&file, &chosen).expect("written");
    assert_eq!(self::file(&dir).load().value, chosen, "the whole value, its defaults too");
}

/// Another version's file couldn't be read, and the settings have none of their own: the first write takes it
/// over late, whole or damaged, and it stays as it was.
#[test]
fn another_versions_file_is_taken_over_at_the_first_write() {
    let whole = as_ron(&played());
    let damaged = whole.replace("volume: 0.25", "volume: \"loud\"");
    for (text, volume) in [(whole, 0.25), (damaged, Options::default().volume)] {
        let dir = TestDir::new("unread_theirs");
        let theirs = dir.path().join("theirs.ron");
        let file = file(&dir);
        let mut chosen = file.load().value;
        hold(&theirs);
        file.take_over_at_write(&theirs);
        let_go(&theirs, Some(&text));
        for subtitles in ["small", "larger"] {
            chosen.subtitles = Some(subtitles.to_owned());
            keep(&file, &chosen).expect("written");
            let expected = Options { volume, subtitles: chosen.subtitles.clone(), ..played() };
            assert_eq!(self::file(&dir).load().value, expected);
        }
        assert_eq!(fs::read_to_string(&theirs).expect("still there"), text);
        assert_eq!(dir.listing(), ["settings.lock", "settings.ron", "theirs.ron"]);
    }
}

/// Still unreadable, it's never touched, and the player's changes are kept without it. Once the settings have
/// a file of their own, another copy's included, that one counts.
#[test]
fn another_versions_file_that_cant_be_read_is_left_alone() {
    let dir = TestDir::new("unread_theirs_still");
    let theirs = dir.path().join("theirs.ron");
    hold(&theirs);
    let (file, second) = (file(&dir), file(&dir));
    file.take_over_at_write(&theirs);
    second.take_over_at_write(&theirs);
    let chosen = Options { volume: 0.5, ..Options::default() };
    keep(&file, &chosen).expect("written");
    assert_eq!(self::file(&dir).load().value, chosen);
    assert_eq!(fs::read_to_string(theirs.join("inside")).expect("untouched"), "theirs");
    assert_eq!(dir.listing(), ["settings.lock", "settings.ron", "theirs.ron"]);

    let_go(&theirs, Some(&as_ron(&played())));
    keep(&second, &Options { language: "fr".to_owned(), ..Options::default() }).expect("written");
    assert_eq!(self::file(&dir).load().value, Options { language: "fr".to_owned(), ..chosen });
}

/// The settings had no file at the start and another copy of the game has made one since, which can't be read. It's
/// what's in the way, so it goes aside whole, and the other version's file doesn't stand in for it.
#[test]
fn a_file_that_turned_up_and_cant_be_read_is_moved_aside_too() {
    let dir = TestDir::new("unread_turned_up");
    let theirs = dir.path().join("theirs.ron");
    fs::write(&theirs, as_ron(&played())).expect("another version's");
    let file = file(&dir);
    let chosen = Options { volume: 0.5, ..file.load().value };
    file.take_over_at_write(&theirs);
    hold(file.path());
    keep(&file, &chosen).expect("written");
    assert_eq!(self::file(&dir).load().value, chosen);
    assert_eq!(dir.listing(), ["settings.lock", "settings.ron", "settings.ron.unread.1", "theirs.ron"]);
}

/// There was no file at the start, and a backup or another copy of the game has put one there since. The launch hasn't
/// read it any more than one that it couldn't read.
#[test]
fn a_file_that_turns_up_loses_only_what_the_launch_changed() {
    let dir = TestDir::new("turned_up");
    let file = file(&dir);
    let mut chosen = file.load().value;
    fs::write(file.path(), as_ron(&played())).expect("a backup's");
    for volume in [0.5, 0.75] {
        chosen.volume = volume;
        keep(&file, &chosen).expect("written");
        assert_eq!(self::file(&dir).load().value, Options { volume, ..played() });
    }
    assert_eq!(dir.listing(), ["settings.lock", "settings.ron", "settings.ron.unread.1"]);
    let aside = dir.path().join("settings.ron.unread.1");
    assert_eq!(fs::read_to_string(aside).expect("kept aside"), as_ron(&played()));
}

/// The same where the launch was to make the file from another version's. It finds one there and writes nothing, and
/// with its first change, what it took over goes over that file too.
#[test]
fn a_file_that_turns_up_before_one_is_made_is_kept_too() {
    let dir = TestDir::new("turned_up_create");
    let file = file(&dir);
    file.load();
    let taken_over = Options { language: "fr".to_owned(), ..Options::default() };
    fs::write(file.path(), as_ron(&played())).expect("another copy's");
    assert!(!file.create(&file.snapshot(&taken_over).expect("snapshot")).expect("looked"));
    assert_eq!(fs::read_to_string(file.path()).expect("it stays"), as_ron(&played()));
    assert_eq!(dir.listing(), ["settings.lock", "settings.ron"]);

    keep(&file, &Options { volume: 0.5, ..taken_over }).expect("written");
    let expected = Options { volume: 0.5, language: "fr".to_owned(), ..played() };
    assert_eq!(self::file(&dir).load().value, expected);
    let aside = dir.path().join("settings.ron.unread.1");
    assert_eq!(fs::read_to_string(aside).expect("kept aside"), as_ron(&played()));
}

/// A new player's first write, and a file made from another version's, put the snapshot there as it is, and so does
/// every later write. The type has no fields, so a write that laid changes over anything would fail.
#[test]
fn a_first_start_writes_what_it_has() {
    #[derive(Default, TypePath, Serialize, Deserialize)]
    #[type_path = "sapphire::save_test"]
    struct Bare(u32);
    impl Versioned for Bare {
        const VERSION: u32 = 1;
    }

    // Where a write's last step always fails, the new file is there all the same.
    for fails in [false, true] {
        for creates in [false, true] {
            let dir = TestDir::new("first_start");
            let file = SettingsFile::<Bare>::new(dir.path(), "settings", move |path, bytes| {
                durable_replace(path, bytes)?;
                if fails { Err(io::Error::other("injected")) } else { Ok(()) }
            });
            assert!(matches!(file.load().outcome, SettingsOutcome::Missing));
            let first = file.snapshot(&Bare(5)).expect("snapshot");
            let made =
                if creates { file.create(&first).map(|made| assert!(made)) } else { file.write(&first) };
            assert_eq!(made.is_err(), fails);
            assert_eq!(fs::read(file.path()).expect("made"), first.as_bytes());
            let later = file.snapshot(&Bare(0)).expect("snapshot");
            assert_eq!(file.write(&later).is_err(), fails);
            assert_eq!(fs::read(file.path()).expect("written"), later.as_bytes());
            assert_eq!(dir.listing(), ["settings.lock", "settings.ron"]);
        }
    }
}

/// A second look and its write are one turn of the writer's lock: another copy of the game can't write between them.
#[cfg(unix)]
#[test]
fn a_second_look_and_its_write_are_one_turn_of_the_lock() {
    use std::cell::RefCell;

    thread_local! {
        static AT_LOOK: RefCell<Option<Box<dyn FnOnce()>>> = RefCell::default();
        static HELD: RefCell<Option<fs::File>> = RefCell::default();
    }
    fn looked<'de, D: serde::Deserializer<'de>>(volume: D) -> Result<u32, D::Error> {
        if let Some(at_look) = AT_LOOK.take() {
            at_look();
        }
        u32::deserialize(volume)
    }
    #[derive(Default, TypePath, Serialize, Deserialize)]
    #[type_path = "sapphire::save_test"]
    struct Looked {
        #[serde(deserialize_with = "looked")]
        volume: u32,
    }
    impl Versioned for Looked {
        const VERSION: u32 = 1;
    }

    let dir = TestDir::new("settings_turn");
    let file = SettingsFile::<Looked>::new(dir.path(), "settings", |path, bytes| {
        let lock = HELD.take().expect("the write looked first");
        assert!(matches!(lock.try_lock(), Err(fs::TryLockError::WouldBlock)), "the look's lock was let go");
        durable_replace(path, bytes)
    });
    file.load();
    fs::write(file.path(), to_ron(&Looked { volume: 1 }).expect("written out")).expect("turned up");
    let lock_path = file.lock_path.clone();
    AT_LOOK.set(Some(Box::new(move || {
        // Without its name, a lock that's taken again is another file's.
        HELD.set(Some(fs::File::open(&lock_path).expect("the lock")));
        fs::remove_file(&lock_path).expect("its name");
    })));
    file.write(&file.snapshot(&Looked { volume: 2 }).expect("snapshot")).expect("written");
}

/// Somebody holds the lock whenever the file is written: after a second look, plainly and the first time.
#[test]
fn every_write_holds_the_lock() {
    let dir = TestDir::new("settings_lock");
    let (file, chosen) = unread_launch(&dir);
    let lock_path = file.lock_path.clone();
    let holding = move |path: &Path, bytes: &[u8]| {
        let lock = fs::File::open(&lock_path)?;
        assert!(matches!(lock.try_lock(), Err(fs::TryLockError::WouldBlock)), "nobody holds the lock");
        fs::write(path, bytes)
    };
    let file = SettingsFile { replace: Arc::new(holding), ..file };
    keep(&file, &Options { volume: 0.5, ..chosen }).expect("after a second look");
    file.load();
    keep(&file, &played()).expect("a plain one");
    fs::remove_file(file.path()).expect("gone");
    file.load();
    keep(&file, &played()).expect("a first one");
}

/// Two copies of the game have found no file. The second's first write waits for its turn of the lock while the first
/// makes one, and looks for it only then.
#[test]
fn a_first_write_looks_for_a_file_in_its_own_turn() {
    let dir = TestDir::new("first_turn");
    let second = file(&dir);
    let chosen = Options { volume: 0.5, ..second.load().value };
    let snapshot = second.snapshot(&chosen).expect("snapshot");
    std::thread::scope(|scope| {
        let lock = fs::File::create(&second.lock_path).expect("the lock");
        lock.lock().expect("the first's turn");
        let write = scope.spawn(|| second.write(&snapshot));
        // Time to look too early. On a slow machine the test shows less, and never fails for it.
        std::thread::sleep(std::time::Duration::from_millis(100));
        fs::write(second.path(), as_ron(&played())).expect("the first's");
        drop(lock);
        write.join().expect("ran").expect("written");
    });
    assert_eq!(file(&dir).load().value, Options { volume: 0.5, ..played() });
}

/// A new player's first write fails on a full disk, and a backup puts a file there before the next. That one looks too.
#[test]
fn a_first_write_that_failed_leaves_the_look_to_the_next() {
    let dir = TestDir::new("first_fails");
    let full = std::sync::atomic::AtomicBool::new(true);
    let file = SettingsFile::<Options>::new(dir.path(), "settings", move |path, bytes| {
        if full.swap(false, std::sync::atomic::Ordering::Relaxed) {
            return Err(io::ErrorKind::StorageFull.into());
        }
        durable_replace(path, bytes)
    });
    let chosen = Options { volume: 0.5, ..file.load().value };
    keep(&file, &chosen).expect_err("full");
    fs::write(file.path(), as_ron(&played())).expect("a backup's");
    keep(&file, &chosen).expect("written");
    assert_eq!(file.load().value, Options { volume: 0.5, ..played() });
}

/// What could be read of a damaged file is the launch's own value: a field put at its default is kept.
#[test]
fn a_repaired_launch_writes_its_whole_value() {
    let dir = TestDir::new("repaired_whole");
    let file = file(&dir);
    fs::write(file.path(), as_ron(&played()).replace("Sized(1280, 720)", "Sized(1280, tall)"))
        .expect("damaged");
    let loaded = file.load();
    assert!(matches!(loaded.outcome, SettingsOutcome::Repaired { .. }), "{:?}", loaded.outcome);
    let chosen = Options { volume: Options::default().volume, ..loaded.value };
    keep(&file, &chosen).expect("written");
    assert_eq!(self::file(&dir).load().value, chosen);
}

/// What a virus scanner or a backup does: while it has the file open without sharing it, nothing can read,
/// move or replace it.
#[cfg(windows)]
#[test]
fn a_file_another_program_has_open_waits_for_it() {
    use std::os::windows::fs::OpenOptionsExt as _;

    let dir = TestDir::new("unread_windows");
    let file = file(&dir);
    let theirs = dir.path().join("theirs.ron");
    fs::write(&theirs, as_ron(&played())).expect("another version's");
    // Shared with nobody, or only with who renames or deletes it (`FILE_SHARE_DELETE`).
    for share in [0, 4] {
        let hold =
            |path: &Path| fs::OpenOptions::new().read(true).share_mode(share).open(path).expect("held");
        fs::write(file.path(), as_ron(&played())).expect("the player's file");
        let before = dir.listing();
        let held = hold(file.path());
        let loaded = file.load();
        assert!(matches!(loaded.outcome, SettingsOutcome::Unreadable(_)), "{:?}", loaded.outcome);
        let chosen = Options { volume: 0.5, ..loaded.value };
        keep(&file, &chosen).expect_err("still held");
        drop(held);
        assert_eq!(fs::read_to_string(file.path()).expect("let go"), as_ron(&played()));
        assert_eq!(dir.listing().len(), before.len() + usize::from(share == 0), "only the lock is new");
        keep(&file, &chosen).expect("written");
        assert_eq!(self::file(&dir).load().value, Options { volume: 0.5, ..played() });

        // Another version's file waits in the same way.
        fs::remove_file(file.path()).expect("gone");
        let held = hold(&theirs);
        file.take_over_at_write(&theirs);
        keep(&file, &chosen).expect_err("still held");
        assert!(!file.path().exists(), "nothing stands in for it");
        drop(held);
        keep(&file, &chosen).expect("written");
        assert_eq!(self::file(&dir).load().value, Options { volume: 0.5, ..played() });
    }
}

#[test]
fn a_file_that_is_there_isnt_created_again() {
    let dir = TestDir::new("settings_create");
    let file = file(&dir);
    let created = |value: &Options| file.create(&file.snapshot(value).expect("snapshot")).expect("looked");
    assert!(created(&played()));
    assert!(!created(&Options::default()));
    assert_eq!(file.load().value, played());
}

#[test]
fn a_write_stopped_at_any_step_leaves_a_whole_file() {
    for step in Step::ALL {
        for fault in [Fault::Fail, Fault::Die] {
            let context = format!("{step:?}, {fault:?}");
            let dir = TestDir::new("settings_steps");
            let file = file(&dir);
            file.write(&file.snapshot(&Options::default()).expect("snapshot")).expect("write");

            let faulty = SettingsFile::<Options>::new(dir.path(), "settings", faulty_replace(step, fault));
            let snapshot = faulty.snapshot(&played()).expect("snapshot");
            let mut result = None;
            assert_eq!(died(|| result = Some(faulty.write(&snapshot))), fault == Fault::Die, "{context}");
            assert!(result.is_none_or(|result| result.is_err()), "{context}");

            let loaded = file.load();
            assert!(matches!(loaded.outcome, SettingsOutcome::Read), "{context}: {:?}", loaded.outcome);
            let expected = if step.after_rename() { played() } else { Options::default() };
            assert_eq!(loaded.value, expected, "{context}");

            file.write(&file.snapshot(&played()).expect("snapshot")).expect(&context);
            assert_eq!(file.load().value, played(), "{context}");
        }
    }
}

#[test]
fn a_comment_before_a_damaged_envelope_cannot_hide_intact_fields() {
    let dir = TestDir::new("settings_lexical_boundary");
    let file = file(&dir);
    let text = edited(&file, |text| {
        format!("/* data: (fake: 9) */\n{}", text.replace("volume: 0.25", "volume: broken"))
    });
    let (value, dropped) = repaired(&dir, &file, text.as_bytes());
    assert_eq!(value, Options { volume: 1.0, ..played() });
    assert_eq!(dropped, ["volume"]);
}

#[test]
fn exhausted_aside_numbering_still_returns_and_persists_usable_settings() {
    let dir = TestDir::new("settings_aside_exhausted");
    let file = file(&dir);
    edited(&file, |text| text.replace("volume: 0.25", "volume: broken"));
    let aside = dir.path().join(format!("settings.ron.bad.{}", u64::MAX));
    fs::write(&aside, "retained").expect("aside");
    let loaded = file.load();
    assert!(matches!(loaded.outcome, SettingsOutcome::Repaired { kept_aside: None, .. }));
    assert_eq!(loaded.value, Options { volume: 1.0, ..played() });
    assert!(matches!(file.load().outcome, SettingsOutcome::Read));
    assert_eq!(fs::read_to_string(aside).expect("retained"), "retained");
}

#[test]
fn a_repair_rereads_after_a_writer_finishes_its_transaction() {
    use std::cell::RefCell;
    use std::sync::mpsc;

    thread_local! {
        static AFTER_PARSE: RefCell<Option<Box<dyn FnOnce()>>> = RefCell::new(None);
    }
    #[derive(Debug, PartialEq, TypePath, Serialize)]
    #[type_path = "sapphire::save_test"]
    struct Concurrent {
        a: u32,
        b: u32,
    }
    impl Default for Concurrent {
        fn default() -> Self {
            Self { a: 1, b: 2 }
        }
    }
    impl<'de> Deserialize<'de> for Concurrent {
        fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            let result = Strict::deserialize(deserializer).map(|value| Self { a: value.a, b: value.b });
            AFTER_PARSE.with(|hook| {
                let hook = hook.borrow_mut().take();
                if let Some(hook) = hook {
                    hook();
                }
            });
            result
        }
    }
    impl Versioned for Concurrent {
        const VERSION: u32 = 1;
    }

    let dir = TestDir::new("settings_repair_transaction");
    let file = SettingsFile::<Concurrent>::new(dir.path(), "settings", durable_replace);
    fs::write(
        file.path(),
        "(type: \"sapphire::save_test::Concurrent\", version: 1, data: (a: 7, b: broken))",
    )
    .expect("damaged");
    let (read_tx, read_rx) = mpsc::channel();
    let (written_tx, written_rx) = mpsc::channel();
    let reader = file.clone();
    let thread = std::thread::spawn(move || {
        AFTER_PARSE.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                read_tx.send(()).expect("tell writer");
                written_rx.recv().expect("writer finished");
            }))
        });
        reader.load()
    });
    read_rx.recv().expect("reader has parsed the old damaged bytes");
    file.write(&file.snapshot(&Concurrent { a: 99, b: 88 }).expect("snapshot")).expect("write newer");
    written_tx.send(()).expect("release reader");
    let loaded = thread.join().expect("load finished");
    assert_eq!(loaded.value, Concurrent { a: 99, b: 88 });
    assert!(matches!(loaded.outcome, SettingsOutcome::Read));
    assert!(!dir.listing().iter().any(|name| name.contains(".bad.")), "a valid writer's file needs no aside");

    // Two repairers start from the same damaged snapshot. The second must reread the first's
    // committed repair rather than labelling repaired bytes as damaged.
    let damaged = "(type: \"sapphire::save_test::Concurrent\", version: 1, data: (a: 7, b: broken))";
    fs::write(file.path(), damaged).expect("damage again");
    let barrier = Arc::new(std::sync::Barrier::new(2));
    let readers: Vec<_> = (0..2)
        .map(|_| {
            let reader = file.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                AFTER_PARSE.with(|hook| {
                    *hook.borrow_mut() = Some(Box::new(move || {
                        barrier.wait();
                    }))
                });
                reader.load()
            })
        })
        .collect();
    let loaded: Vec<_> = readers.into_iter().map(|thread| thread.join().expect("load")).collect();
    assert!(loaded.iter().all(|loaded| loaded.value == Concurrent { a: 7, b: 2 }));
    assert_eq!(
        loaded.iter().filter(|loaded| matches!(loaded.outcome, SettingsOutcome::Repaired { .. })).count(),
        1
    );
    let asides: Vec<_> = dir.listing().into_iter().filter(|name| name.contains(".bad.")).collect();
    assert_eq!(asides.len(), 1);
    assert_eq!(fs::read_to_string(dir.path().join(&asides[0])).expect("damaged aside"), damaged);
}

#[test]
fn one_model_round_trips_through_each_store_in_its_own_encoding() {
    let dir = TestDir::new("snapshot_types");
    let settings = SettingsFile::new(dir.path(), "prefs", durable_replace);
    let progress = crate::ProgressStore::new(dir.path(), "copy", durable_replace);
    let value = Options { volume: 0.5, ..Options::default() };
    let text = settings.snapshot(&value).unwrap();
    let binary = progress.snapshot(&value).unwrap();
    assert_ne!(text.as_bytes(), binary.as_bytes());
    settings.write(&text).unwrap();
    progress.write(&binary).unwrap();
    assert_eq!(settings.load().value, value);
    assert_eq!(progress.load().unwrap().unwrap().value, value);
}
