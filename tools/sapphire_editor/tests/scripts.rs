//! Command scripts, as `--run` reads them: every UI, panes, docking and audition kittest has a twin here,
//! by the same name in the module of the same name, that says in commands what the kittest says with a pointer and
//! keys, and reaches the same document bytes. What isn't a command (a window's close, a file changed by someone
//! else, the clock) is said as the kittest says it. Then a session recorded with `--record` while kittest input
//! drives it, replayed by the binary's `--run` to the same bytes and the same frame, and the palette.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use egui::{Key, Modifiers, Pos2, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{By, NodeT, Queryable};
use sapphire_assets::cue::{Bus, Cue};
use sapphire_assets::mix::Mix;
use sapphire_editor::audio::Picked;
use sapphire_editor::capture;
use sapphire_editor::commands::{Command, Picked as Field, SCRIPT_SUFFIX, Script};
use sapphire_editor::link::Pushed;
use sapphire_editor::screen::{Aspect, StandIn};
use sapphire_editor::shell::Pane;
use sapphire_editor::weather::Scrubbed;
use sapphire_editor::{Editor, Options};
use sapphire_moves::MoveSetDocument;
use sapphire_stage::scene::TownLook;
use sapphire_time::Stopwatch;

mod audition_cook;
mod foliage_cook;
mod refusing_cook;
mod water_cook;

const PLAYER: &str = include_str!("../../../content/combat/player/player.moves.ron");
const PLAYER_META: &str = include_str!("../../../content/combat/player/player.moves.ron.meta");
const WARRIOR: &str = include_str!("../../../content/combat/enemy/warrior.moves.ron");
const SLICE: &str = include_str!("../../../crates/sapphire_moves/test_content/slice.moves.ron");
const CUE: &str = include_str!("../../../content/audio/hit_heavy.cue.ron");
const PROVING_GROUND: &str = include_str!("../../../content/zones/proving_ground/proving_ground.zone.ron");
const SQUARE_LOOK: &str = include_str!("../../../content/sequences/square_look.timeline.ron");
const COURT_GATE: &str = include_str!("../../../content/zones/lantern_ward/court_gate.timeline.ron");
const FACE_LANE: &str = include_str!("../../../crates/sapphire_timeline/test_content/face_lane.timeline.ron");
const HOLDS: &str = include_str!("../../../crates/sapphire_timeline/test_content/holds.timeline.ron");
const CHARACTER_SCREEN: &str = include_str!("../../../content/ui/character.ui.ron");
const CHARACTER_SCREEN_META: &str = include_str!("../../../content/ui/character.ui.ron.meta");
const CHARACTER_MODEL: &str = include_str!("../../../content/ui/character.model.ron");
const HUD_MODEL: &str = include_str!("../../../content/ui/hud.model.ron");
const LOOKDEV_DAY: &str = include_str!("../../../content/lookdev/lookdev_day.ron");
const LOOKDEV_RIGS: &str = include_str!("../../../content/lookdev/lookdev_light_rigs.ron");
const CAVE_DAY: &str = include_str!("../../../content/looks/biomes/cave_day.ron");
const PRESETS: &str = include_str!("../../../content/weather/presets.weather.ron");
const WEATHER_DAY: &str = include_str!("zones/weather_day.zone.ron");
const MIX: &str = include_str!("../../../content/audio/game.mix.ron");
const MIX_META: &str = include_str!("../../../content/audio/game.mix.ron.meta");
const EFFECTS: &str = include_str!("../../../crates/sapphire_vfx/default_effects.ron");
const CHARACTER_RAMP: &str = include_str!("../../../content/lookdev/character/character.ramp.ron");
const HERO_SKIN: &str = include_str!("../../../content/combat/hero/hero_skin.material.ron");
/// The skin's daylight ramp in [`CHARACTER_RAMP`]: stops at 0, 0.7 and 1.
const SKIN_DAY: &str = r#"materials["skin"].day[0].stops"#;
/// The skin's daylight stops once "Add a stop" puts one at 0.35, as the widget writes them (its kittest in
/// `tests/panes.rs` holds the file to this).
const SKIN_DAY_ADDED: &str = r##"[(at: 0.0, color: "#c0b8bc", interpolation: None), (at: 0.35, color: "#c4bcbe", interpolation: None), (at: 0.7, color: "#c8c0c0", interpolation: None), (at: 1.0, color: "#d0c6c4", interpolation: None)]"##;

/// The first move's first hit volume and first cue, as a script names them.
const HIT: &str = "(mv: 0, track: Hitboxes, index: 0)";
const FIRST_CUE: &str = "(mv: 0, track: Cues, index: 0)";
/// The cue the typing kittests type over, and what they type.
const CUE_NAME: &str = "\"swing_windup\"";
const TYPED_NAME: &str = "\"typed_name\"";

/// A directory of this test's own, gone when it ends.
struct TestDir(PathBuf);

impl TestDir {
    fn new(name: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir()
            .join(format!("sapphire_editor_scripts_{name}_{}_{unique}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("a temp dir");
        Self(dir)
    }

    fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().expect("a parent")).expect("its folder");
        fs::write(&path, text).expect("a test file");
        path
    }

    /// A cue at `name` with a sidecar of its own, as the audio pane lists only a cue with an ID.
    fn cue(&self, name: &str, text: &str) -> PathBuf {
        let path = self.write(name, text);
        let id = sapphire_document::identity::new_id().expect("an ID");
        let sidecar = sapphire_document::identity::sidecar_text(id, None);
        fs::write(sapphire_document::identity::sidecar_path(&path), sidecar).expect("its sidecar");
        path
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// An editor as `--run` starts one on `file`: no cook, and a port nobody has.
fn editor(dir: &TestDir, file: Option<&Path>) -> Editor {
    Editor::new(Options {
        file: file.map(Path::to_owned),
        content: Some(dir.0.join("no cook here")),
        link: Some("127.0.0.1:9".parse().expect("an address")),
        pipeline: None,
        game: None,
    })
}

/// Runs `commands`, a version-1 script's list as a person writes one, from a script file in `dir`, as `--run`
/// does: its documents are named from the script's own folder.
#[track_caller]
fn run(editor: &mut Editor, dir: &TestDir, commands: &str) {
    let path = dir.0.join(format!("twin{SCRIPT_SUFFIX}"));
    fs::write(&path, format!("(version: 1, commands: [{commands}])")).expect("a script");
    let script = Script::read(&path).unwrap_or_else(|error| panic!("{error}"));
    if let Err(error) = editor.run_script(&script) {
        panic!("{error}");
    }
}

/// Runs one command that the editor must refuse, and says why it did.
#[track_caller]
fn refused(editor: &mut Editor, command: &str) -> String {
    let command = Command::parse(command).unwrap_or_else(|error| panic!("{error}"));
    editor.run(command).expect_err("refused")
}

fn text_of(editor: &Editor) -> String {
    editor.current().expect("a file").text().to_owned()
}

fn file(path: &Path) -> String {
    fs::read_to_string(path).expect("the file")
}

fn parse(text: &str) -> MoveSetDocument {
    MoveSetDocument::parse(text).expect("it parses")
}

/// `text` with the only `old` in `move_name`'s entry replaced, as someone in a text editor would.
fn hand_edit(text: &str, move_name: &str, old: &str, new: &str) -> String {
    let start = text.find(&format!("name: \"{move_name}\"")).expect("the move's there");
    let at = start + text[start..].find(old).expect("the text's there");
    format!("{}{new}{}", &text[..at], &text[at + old.len()..])
}

/// Whether two whole files are the same, saying where they first aren't rather than printing both.
#[track_caller]
fn assert_same(actual: &str, expected: &str, what: &str) {
    if actual == expected {
        return;
    }
    let at = actual.bytes().zip(expected.bytes()).take_while(|(a, b)| a == b).count();
    let around = |text: &'_ str| -> String {
        let bytes = text.as_bytes();
        String::from_utf8_lossy(&bytes[at.saturating_sub(70)..(at + 70).min(bytes.len())]).into_owned()
    };
    panic!("{what}: differs at byte {at}\nactual:   {:?}\nexpected: {:?}", around(actual), around(expected));
}

/// A drag of the first move's first hit volume to `from..to`, as the timeline says one in commands.
fn drag_window(from: u32, to: u32) -> String {
    format!(r#"Begin("drag a window"), SetWindow(entry: {HIT}, from: {from}, to: {to}), End,"#)
}

/// Two passes of the interface, as a window's frames would draw, with no window.
fn draw(editor: &mut Editor) {
    let ctx = egui::Context::default();
    for pass in 0..2 {
        let mut output = ctx.run_ui(capture::raw_input(1400, 900, f64::from(pass) * 0.1), |ui| editor.ui(ui));
        output.textures_delta.clear();
    }
}

/// Polls the editor, a second later each time, until `done`.
fn poll_until(editor: &mut Editor, what: &str, done: impl Fn(&Editor) -> bool) {
    let started = Stopwatch::start();
    let mut now = 100.0;
    while !done(editor) {
        assert!(started.elapsed() < Duration::from_secs(30), "never saw {what}");
        now += 10.0;
        editor.poll(now);
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The name of every kittest in `source`.
fn kittests(source: &str) -> Vec<&str> {
    source.split("#[test]\nfn ").skip(1).map(|rest| rest.split('(').next().expect("a name")).collect()
}

/// Every kittest has its twin, by its name, in the module of its file's name.
#[test]
fn every_kittest_has_a_command_script_twin() {
    let here = include_str!("scripts.rs");
    for (module, source) in [
        ("ui", include_str!("ui.rs")),
        ("panes", include_str!("panes.rs")),
        ("docking", include_str!("docking.rs")),
        ("audition", include_str!("audition.rs")),
    ] {
        let start = here.find(&format!("\nmod {module} {{")).unwrap_or_else(|| panic!("mod {module}"));
        let body = &here[start..];
        let body = &body[..body[1..].find("\nmod ").map_or(body.len(), |end| end + 1)];
        let names = kittests(source);
        let minimum = if module == "audition" { 10 } else { 12 };
        assert!(names.len() >= minimum, "{module}: {names:?}");
        for name in names {
            assert!(body.contains(&format!("fn {name}()")), "{module}::{name} has no twin");
        }
    }
}

#[test]
fn help_succeeds_and_an_unknown_option_fails() {
    for flag in ["--help", "-h", "--unknown"] {
        let output = Process::new(env!("CARGO_BIN_EXE_sapphire_editor")).arg(flag).output().expect("runs");
        if flag == "--unknown" {
            assert!(!output.status.success());
            assert!(String::from_utf8_lossy(&output.stderr).contains("unknown argument"));
        } else {
            assert!(output.status.success());
            assert!(String::from_utf8_lossy(&output.stdout).contains(sapphire_editor::cli::USAGE));
        }
    }
}

#[test]
fn a_capture_can_use_the_graphs_default_layout() {
    let dir = TestDir::new("layout_warning");
    let graph = dir.write("pair.animgraph.ron", include_str!("graphs/pair.animgraph.ron"));
    let layout = sapphire_document::graph_layout::layout_path(&graph).expect("layout");
    fs::create_dir(&layout).expect("unreadable optional layout");
    let capture = |target: &str| {
        Process::new(env!("CARGO_BIN_EXE_sapphire_editor"))
            .arg(&graph)
            .env("SAPPHIRE_LOG", "warn")
            .args(["--capture", target, "--size", "800x500", "--content", "no cook"])
            .current_dir(&dir.0)
            .output()
            .expect("runs")
    };
    let output = capture("graph.png");
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(fs::read(dir.0.join("graph.png")).expect("capture").starts_with(b"\x89PNG"));
    assert!(String::from_utf8_lossy(&output.stderr).contains("the layout doesn't open"));
    fs::write(&graph, [0xff]).expect("unreadable graph");
    assert!(!capture("bad.png").status.success());
    assert!(!dir.0.join("bad.png").exists());
}

/// A file of no kind is refused at `Open`, saying why, and nothing is opened as another kind or written beside it:
/// a fog card's material (a family with no kind yet), a material whose envelope doesn't read, a name no kind has.
#[test]
fn a_file_of_no_kind_is_refused_and_no_sidecar_is_written() {
    let dir = TestDir::new("no_kind");
    let mist = include_str!("../../../content/samples/environment/mist.material.ron");
    for (name, text, why) in [
        ("mist.material.ron", mist, "a material of `sapphire::render::FogCardMaterial`"),
        ("broken.material.ron", "(not an envelope", "a material whose envelope doesn't read"),
        ("notes.ron", "(version: 1)", "no kind of document this editor edits has a name like it"),
    ] {
        let path = dir.write(name, text);
        let mut editor = editor(&dir, None);
        let refused = refused(&mut editor, &Command::Open(path.clone()).to_text());
        assert!(refused.contains(name) && refused.contains(why), "{name}: {refused}");
        assert!(editor.current().is_none(), "{name}: nothing opened");
        assert!(!path.with_file_name(format!("{name}.meta")).exists(), "{name}: no sidecar written");
        assert_eq!(file(&path), text, "{name}: untouched");
    }
}

#[test]
fn play_distinguishes_a_missing_move_set_from_an_unreadable_one() {
    use sapphire_assets::{
        AssetId, AssetKind,
        pack::{Codec, PackAsset, write_pack},
    };
    use sapphire_document::identity::{sidecar_path, sidecar_text};
    use sapphire_editor::{
        cooked::Cook,
        play::{Snapshot, fight_documents},
    };

    let dir = TestDir::new("play_moves");
    let path = dir.write("warrior.moves.ron", WARRIOR);
    let id = AssetId::from_bytes([7; 16]);
    fs::write(sidecar_path(&path), sidecar_text(id, None)).expect("moves ID");
    let editor = editor(&dir, Some(&path));
    for key in [id.sub_asset("other"), id] {
        let asset = PackAsset::encode(key, AssetKind::MoveSet, Codec::None, b"unreadable", Vec::new(), 1)
            .expect("asset");
        fs::write(dir.0.join("game.spack"), write_pack(vec![asset]).expect("pack")).expect("write");
        let cook = Cook::open(&dir.0).expect("pack");
        let snapshot = Snapshot::take(editor.documents(), Some(&cook), fight_documents(None).expect("fight"));
        if key == id {
            let why = snapshot.expect_err("malformed move set");
            assert!(why.contains("warrior.moves.ron") && why.contains(&id.to_string()), "{why}");
        } else {
            snapshot.expect("standalone move");
        }
    }
}

mod ui {
    use super::*;

    #[test]
    fn public_playback_calls_preserve_phase_across_rate_changes_without_ui() {
        let dir = TestDir::new("playback_clock");
        let path = dir.write("warrior.moves.ron", WARRIOR);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, "DummyDistance(30.0), Tick(3), Speed(0.25), Play");
        assert!(editor.is_playing());
        run(&mut editor, &dir, "Speed(1.0), Stop");
        assert!(!editor.is_playing());
        assert_eq!(editor.tick(), 3);
        assert_same(&text_of(&editor), WARRIOR, "playing edits nothing");
    }

    #[test]
    fn a_capture_of_the_timeline_reads() {
        let dir = TestDir::new("capture");
        let path = dir.write("warrior.moves.ron", WARRIOR);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, r#"SelectMove("swipe"), Tick(20)"#);
        sapphire_editor::cli::write_frame(&mut editor, 1400, 900, &dir.0.join("timeline.png"))
            .expect("drawn");
        let swipe = parse(WARRIOR).moves.iter().position(|mv| mv.name == "swipe").expect("there");
        run(
            &mut editor,
            &dir,
            &format!("SetWindow(entry: (mv: {swipe}, track: Hitboxes, index: 0), from: 5, to: 200)"),
        );
        assert!(!editor.problems().is_empty());

        // The kittest's edit, by the call it makes.
        let mut by_call = self::editor(&dir, Some(&path));
        let entry = sapphire_editor::edits::EntryRef {
            mv: swipe,
            track: sapphire_editor::edits::Track::Hitboxes,
            index: 0,
        };
        let edit = by_call
            .moves_document_mut()
            .expect("a file")
            .together("too far", |text| sapphire_editor::edits::set_window(text, entry, 5, 200));
        edit.expect("an edit");
        assert_same(&text_of(&editor), &text_of(&by_call), "the text");
    }

    /// `--run` with `--capture` draws what `--capture` alone draws, for the same move and tick, to the byte.
    #[test]
    fn the_binary_captures_a_frame_with_no_window() {
        let dir = TestDir::new("binary");
        let path = dir.write("warrior.moves.ron", WARRIOR);
        let editor = |args: &[&str]| {
            Process::new(env!("CARGO_BIN_EXE_sapphire_editor"))
                .arg(&path)
                .args(args)
                .args(["--link", "127.0.0.1:9", "--content"])
                .arg(dir.0.join("no cook here"))
                .current_dir(&dir.0)
                .output()
                .expect("it runs")
        };
        dir.write(
            &format!("swipe{SCRIPT_SUFFIX}"),
            r#"(version: 1, commands: [SelectMove("swipe"), Tick(12)])"#,
        );
        let output =
            editor(&["--run", &format!("swipe{SCRIPT_SUFFIX}"), "--capture", "ran.png", "--size", "800x500"]);
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let output =
            editor(&["--capture", "captured.png", "--move", "swipe", "--tick", "12", "--size", "800x500"]);
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let ran = fs::read(dir.0.join("ran.png")).expect("a PNG");
        assert!(ran.len() > 1000);
        assert!(ran == fs::read(dir.0.join("captured.png")).expect("a PNG"), "the same frame, to the byte");

        dir.write(
            &format!("none{SCRIPT_SUFFIX}"),
            r#"(version: 1, commands: [Tick(1), SelectMove("no such move")])"#,
        );
        let output = editor(&["--run", &format!("none{SCRIPT_SUFFIX}")]);
        assert!(!output.status.success());
        let said = String::from_utf8_lossy(&output.stderr);
        assert!(said.contains("command 2 of the script") && said.contains("no such move"), "{said}");
        assert_same(&file(&path), WARRIOR, "the file");
    }

    #[test]
    fn the_ui_opens_and_names_its_tracks() {
        let dir = TestDir::new("names");
        let path = dir.write("player.moves.ron", PLAYER);
        dir.write("player.moves.ron.meta", PLAYER_META);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, r#"SelectMove("light_1"), AllTracks(true)"#);
        assert_eq!(editor.selected_move_name(), Some("light_1"));
        assert!(editor.current().is_some_and(|file| !file.is_dirty()));
        assert!(editor.frame().is_none());
        assert_same(&text_of(&editor), PLAYER, "the text");
    }

    #[test]
    fn a_drag_of_a_windows_end_writes_what_a_hand_edit_would() {
        let dir = TestDir::new("drag_end");
        let path = dir.write("player.moves.ron", PLAYER);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            &format!(
                r#"Begin("drag"), SetWindow(entry: {HIT}, from: 7, to: 12), Tick(11), SetWindow(entry: {HIT}, from: 7, to: 13), Tick(12), End"#
            ),
        );
        assert_same(&text_of(&editor), &hand_edit(PLAYER, "light_1", "to: 11,", "to: 13,"), "the text");
        assert_eq!(editor.tick(), 12);
        assert_same(&file(&path), PLAYER, "nothing's saved until it's asked for");
    }

    #[test]
    fn a_drag_on_the_warrior_compiles_to_what_a_hand_edit_compiles_to() {
        let dir = TestDir::new("drag_warrior");
        let path = dir.write("warrior.moves.ron", WARRIOR);
        let mut editor = editor(&dir, Some(&path));
        let document = parse(WARRIOR);
        let swipe = document.moves.iter().position(|mv| mv.name == "swipe").expect("there");
        let window = &document.moves[swipe].hitboxes[0];
        run(
            &mut editor,
            &dir,
            &format!(
                r#"SelectMove("swipe"), Begin("drag"), SetWindow(entry: (mv: {swipe}, track: Hitboxes, index: 0), from: {}, to: {}), End"#,
                window.from - 1,
                window.to
            ),
        );
        let hand = hand_edit(
            WARRIOR,
            "swipe",
            &format!("from: {},", window.from),
            &format!("from: {},", window.from - 1),
        );
        assert_same(&text_of(&editor), &hand, "the text");
    }

    #[test]
    fn a_windows_body_a_cue_and_a_phase_edge_drag_in_ticks() {
        let dir = TestDir::new("drag_more");
        let path = dir.write("player.moves.ron", PLAYER);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            &format!(
                r#"{} Begin("drag"), SetInstant(entry: (mv: 0, track: Cues, index: 1), at: 10), End,
                Begin("drag"), SetPhases(mv: 0, startup: 8, active: 3, recovery: 23), End"#,
                drag_window(8, 12)
            ),
        );
        let body = hand_edit(
            PLAYER,
            "light_1",
            "from: 7,\n                        to: 11,",
            "from: 8,\n                        to: 12,",
        );
        let cue = hand_edit(&body, "light_1", "(name: \"swing\", at: 7)", "(name: \"swing\", at: 10)");
        let edge = hand_edit(
            &cue,
            "light_1",
            "startup: 7,\n                active: 4,",
            "startup: 8,\n                active: 3,",
        );
        assert_same(&text_of(&editor), &edge, "the phase edge");
        run(&mut editor, &dir, "Undo, Undo, Undo");
        assert_same(&text_of(&editor), PLAYER, "the text");
        assert!(!editor.current().expect("a file").is_dirty());
    }

    /// Commands name lengths, not places, so what the kittest holds still is only the drag's last length here.
    #[test]
    fn a_moves_end_held_still_stays_under_the_pointer() {
        let dir = TestDir::new("move_end");
        let path = dir.write("player.moves.ron", PLAYER);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            r#"Begin("drag"), SetPhases(mv: 0, startup: 7, active: 4, recovery: 20),
                SetPhases(mv: 0, startup: 7, active: 4, recovery: 17), End"#,
        );
        let shorter = hand_edit(PLAYER, "light_1", "recovery: 23,", "recovery: 17,");
        assert_same(&text_of(&editor), &shorter, "let go");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), PLAYER, "one undo");
    }

    #[test]
    fn a_refusal_shows_its_move_and_track_and_keeps_the_state() {
        let dir = TestDir::new("refusal");
        let path = dir.write("player.moves.ron", PLAYER);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, &drag_window(7, 37));
        assert_same(
            &text_of(&editor),
            &hand_edit(PLAYER, "light_1", "to: 11,", "to: 37,"),
            "the edit stands",
        );
        let problems = editor.problems();
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert_eq!(problems[0].in_move.as_deref(), Some("light_1"));
        assert_eq!(problems[0].track.as_deref(), Some("hitboxes"));
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), PLAYER, "the text");
        assert!(editor.problems().is_empty());
    }

    #[test]
    fn undo_and_redo_keys_walk_one_gesture_at_a_time() {
        let dir = TestDir::new("undo");
        let path = dir.write("player.moves.ron", PLAYER);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, &format!("{} {}", drag_window(7, 14), drag_window(9, 14)));
        let once = hand_edit(PLAYER, "light_1", "to: 11,", "to: 14,");
        let twice = hand_edit(
            &once,
            "light_1",
            "from: 7,\n                        to: 14,",
            "from: 9,\n                        to: 14,",
        );
        assert_same(&text_of(&editor), &twice, "the text");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), &once, "one undo, the second drag");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), PLAYER, "two, the first");
        assert!(!editor.current().expect("a file").is_dirty());
        run(&mut editor, &dir, "Redo");
        assert_same(&text_of(&editor), &once, "redo");
    }

    #[test]
    fn a_drag_held_through_an_undo_goes_on_as_one_step() {
        let dir = TestDir::new("undo_mid_drag");
        let path = dir.write("player.moves.ron", PLAYER);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            &format!(
                r#"Begin("drag"), SetWindow(entry: {HIT}, from: 7, to: 12), SetWindow(entry: {HIT}, from: 7, to: 13), Undo,
                Begin("drag"), SetWindow(entry: {HIT}, from: 7, to: 14), SetWindow(entry: {HIT}, from: 7, to: 16), End"#
            ),
        );
        assert_same(&text_of(&editor), &hand_edit(PLAYER, "light_1", "to: 11,", "to: 16,"), "the drag's end");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), PLAYER, "one undo for the rest of the drag");
    }

    /// A move made shorter under the playhead brings it back to the move's last tick, where it plays from too.
    #[test]
    fn a_move_made_shorter_keeps_the_playhead_on_it() {
        let dir = TestDir::new("shorter");
        let path = dir.write("warrior.moves.ron", WARRIOR);
        let mut editor = editor(&dir, Some(&path));
        let ticks = parse(WARRIOR).moves.iter().find(|mv| mv.name == "swipe").expect("there").ticks();
        run(&mut editor, &dir, &format!(r#"SelectMove("swipe"), Tick({})"#, ticks - 1));
        assert_eq!(editor.tick(), ticks - 1);
        let shorter = hand_edit(WARRIOR, "swipe", "recovery: 31", "recovery: 21");
        let shorter = hand_edit(&shorter, "swipe", "(from: 46, to: 60,", "(from: 46, to: 50,");
        fs::write(&path, &shorter).expect("written outside");
        poll_until(&mut editor, "the shorter move", |editor| text_of(editor) == shorter);
        assert_eq!(editor.tick(), ticks - 11, "the last tick there is");
        assert_eq!(editor.play_from(), ticks - 11);
    }

    #[test]
    fn a_drag_that_loses_its_button_ends() {
        let dir = TestDir::new("lost_button");
        let path = dir.write("player.moves.ron", PLAYER);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, &format!(r#"Begin("drag"), SetWindow(entry: {HIT}, from: 7, to: 12)"#));
        assert!(editor.current().expect("a file").in_gesture());
        run(&mut editor, &dir, "End");
        assert!(!editor.current().expect("a file").in_gesture());
        assert_ne!(text_of(&editor), PLAYER);
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), PLAYER, "the text");
    }

    #[test]
    fn the_ruler_and_the_keys_scrub_tick_by_tick() {
        let dir = TestDir::new("scrub");
        let path = dir.write("warrior.moves.ron", WARRIOR);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, r#"SelectMove("swipe")"#);
        let ticks = parse(WARRIOR).moves.iter().find(|mv| mv.name == "swipe").expect("there").ticks();
        for tick in [1, 13, 20, ticks - 1] {
            run(&mut editor, &dir, &format!("Tick({tick})"));
            assert_eq!(editor.tick(), tick);
            assert_eq!(editor.frame().expect("a frame").tick, tick, "the simulation's frame");
        }
        run(&mut editor, &dir, "Tick(0), Tick(1), Tick(2)");
        assert_eq!(editor.tick(), 2);
        run(&mut editor, &dir, "Tick(1)");
        assert_eq!(editor.tick(), 1);
        run(&mut editor, &dir, &format!("Tick({})", u32::MAX));
        assert_eq!(editor.tick(), ticks - 1);
        assert_same(&text_of(&editor), WARRIOR, "scrubbing edits nothing");
    }

    #[test]
    fn brackets_set_a_windows_ends_at_the_playhead() {
        let dir = TestDir::new("brackets");
        let path = dir.write("player.moves.ron", PLAYER);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, &format!("Select(Some({HIT})), Tick(5), StartAtPlayhead"));
        let moved = hand_edit(
            PLAYER,
            "light_1",
            "from: 7,\n                        to: 11,",
            "from: 5,\n                        to: 11,",
        );
        assert_same(&text_of(&editor), &moved, "the start, at the playhead");
        run(&mut editor, &dir, "Tick(8), EndAtPlayhead");
        assert_same(
            &text_of(&editor),
            &hand_edit(&moved, "light_1", "to: 11,", "to: 9,"),
            "the end, just past it",
        );
    }

    /// The kittest's Escape is `Cancel`: the window's end goes back with no step.
    #[test]
    fn escape_mid_drag_takes_a_timeline_windows_end_back() {
        let dir = TestDir::new("tl_escape");
        let path = dir.write("player.moves.ron", PLAYER);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            &format!(r#"Begin("drag a window"), SetWindow(entry: {HIT}, from: 7, to: 13), Cancel"#),
        );
        assert_same(&text_of(&editor), PLAYER, "taken back");
        assert_eq!(editor.current().expect("the moves").document().history(), (0, 0), "no step");
    }

    #[test]
    fn an_entry_added_and_deleted_leaves_the_file_as_it_was() {
        let dir = TestDir::new("add");
        let path = dir.write("player.moves.ron", PLAYER);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, "Tick(20), Add(Cues)");
        let after = parse(&text_of(&editor));
        assert_eq!(after.moves[0].cues.len(), parse(PLAYER).moves[0].cues.len() + 1);
        assert!(after.moves[0].cues.iter().any(|cue| cue.at == 20), "at the playhead");
        assert!(editor.selected_entry().is_some(), "and ready to name");
        run(&mut editor, &dir, "Delete");
        assert_same(&text_of(&editor), PLAYER, "the text");
    }

    #[test]
    fn play_from_frame_n_plays_and_returns_to_n() {
        let dir = TestDir::new("play");
        let path = dir.write("warrior.moves.ron", WARRIOR);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, r#"SelectMove("swipe"), Tick(10), Play"#);
        assert!(editor.is_playing());
        run(&mut editor, &dir, "Stop, Speed(0.25), Play, Stop");
        assert!(!editor.is_playing());
        assert!(editor.tick() >= 10);
        assert_same(&text_of(&editor), WARRIOR, "playing edits nothing");
    }

    #[test]
    fn closing_with_unsaved_edits_asks_first() {
        let dir = TestDir::new("quit");
        let path = dir.write("player.moves.ron", PLAYER);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, "Quit");
        assert!(editor.may_quit(), "nothing to lose");

        let dir = TestDir::new("quit_dirty");
        let path = dir.write("player.moves.ron", PLAYER);
        let mut editor = self::editor(&dir, Some(&path));
        run(&mut editor, &dir, &format!("{} Quit", drag_window(7, 12)));
        assert!(!editor.may_quit());
        run(&mut editor, &dir, "CancelQuit");
        assert!(!editor.may_quit());
        run(&mut editor, &dir, "Quit, SaveAndQuit");
        assert!(editor.may_quit());
        assert_same(&file(&path), &text_of(&editor), "saved");
        assert_same(&file(&path), &hand_edit(PLAYER, "light_1", "to: 11,", "to: 12,"), "the drag");
    }

    #[test]
    fn opening_another_document_keeps_the_edits() {
        let dir = TestDir::new("open_dirty");
        dir.write("Cargo.toml", "");
        let path = dir.write("content/player.moves.ron", PLAYER);
        dir.write("content/warrior.moves.ron", WARRIOR);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, &format!(r#"{} Open("content/warrior.moves.ron")"#, drag_window(7, 12)));
        assert_eq!(editor.current().expect("a file").file_name(), "warrior.moves.ron");
        assert_eq!(editor.selected_move_name(), Some("swipe"));
        assert_same(&file(&path), PLAYER, "nothing's written");
        assert!(editor.is_dirty(), "the other's edits count");
        run(&mut editor, &dir, r#"Open("content/player.moves.ron")"#);
        assert_same(&text_of(&editor), &hand_edit(PLAYER, "light_1", "to: 11,", "to: 12,"), "kept");
        assert_eq!(editor.selected_move_name(), Some("light_1"));
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), PLAYER, "and its history");
        assert!(!editor.is_dirty());
    }

    #[test]
    fn a_first_cook_reaches_an_editor_already_open() {
        let dir = TestDir::new("late_cook");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, r#"SelectMove("light_1")"#);
        assert!(!editor.has_cook());
        let cook = dir.0.join("no cook here");
        fs::create_dir_all(&cook).expect("the cook's folder");
        let pack = sapphire_assets::pack::write_pack(Vec::new()).expect("an empty pack");
        fs::write(cook.join("shared.spack"), &pack).expect("a pack");
        poll_until(&mut editor, "the cook", Editor::has_cook);
        assert_same(&text_of(&editor), SLICE, "a cook edits nothing");
    }

    /// What a script leaves on a move of any length draws, and costs what it shows.
    fn draws(text: &str) {
        let dir = TestDir::new("huge");
        let path = dir.write("slice.moves.ron", text);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, &format!(r#"SelectMove("light_1"), Tick({})"#, u32::MAX));
        draw(&mut editor);
        assert_same(&text_of(&editor), text, "drawing edits nothing");
    }

    #[test]
    fn a_move_longer_than_any_can_be_draws_only_what_shows() {
        for recovery in ["400000", "4000000000"] {
            draws(&SLICE.replacen("recovery: 18", &format!("recovery: {recovery}"), 1));
        }
    }

    #[test]
    fn the_largest_numbers_a_document_can_say_draw() {
        for (from, to) in [("startup: 5", "startup: 4294967295"), ("to: 8", "to: 4294967295")] {
            draws(&SLICE.replacen(from, to, 1));
        }
    }

    #[test]
    fn with_no_file_named_the_list_offers_the_repositorys_documents() {
        let dir = TestDir::new("no_file");
        let warrior =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content/combat/enemy/warrior.moves.ron");
        let open = format!("Open({:?})", warrior.display().to_string());
        let mut editor = editor(&dir, None);
        run(&mut editor, &dir, &open);
        assert_eq!(editor.current().expect("a file").file_name(), "warrior.moves.ron");

        let mut editor = self::editor(&dir, Some(&dir.0.join("no such.moves.ron")));
        assert!(editor.notice().is_some());
        run(&mut editor, &dir, &open);
        assert_eq!(editor.current().expect("a file").file_name(), "warrior.moves.ron");
        assert_same(&text_of(&editor), WARRIOR, "opening edits nothing");
    }

    /// With no device the push fails; the save is the same.
    #[test]
    fn save_and_push_shows_what_the_device_says() {
        let dir = TestDir::new("push");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, &format!("{} SaveAndPush", drag_window(5, 9)));
        let first = hand_edit(SLICE, "light_1", "to: 8,", "to: 9,");
        assert_same(&file(&path), &first, "saved");
        run(&mut editor, &dir, &drag_window(5, 10));
        assert_same(&text_of(&editor), &hand_edit(SLICE, "light_1", "to: 8,", "to: 10,"), "the edit");
        run(&mut editor, &dir, "SaveAndPush, Undo");
        assert_same(&text_of(&editor), &first, "the text");
    }

    #[test]
    fn a_push_with_no_device_says_so() {
        let dir = TestDir::new("no_device");
        let path = dir.write("player.moves.ron", PLAYER);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, &format!("{} SaveAndPush", drag_window(7, 12)));
        assert_same(&file(&path), &text_of(&editor), "the file");
        assert!(!editor.current().expect("a file").is_dirty());
        poll_until(&mut editor, "the failure", |editor| {
            matches!(editor.link().last_push(), Some(Pushed::Failed(_)))
        });
    }

    fn typed() -> String {
        SLICE.replacen(CUE_NAME, TYPED_NAME, 1)
    }

    /// A name typed over the slice's first cue and let go, as a script says it.
    fn type_name(name: &str) -> String {
        format!(r#"Select(Some({FIRST_CUE})), SetValue(entry: {FIRST_CUE}, path: "name", value: {name:?}),"#)
    }

    #[test]
    fn escape_takes_back_what_is_being_typed() {
        let dir = TestDir::new("typed_escape");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, &format!("Select(Some({FIRST_CUE}))"));
        let why =
            refused(&mut editor, &format!(r#"SetValue(entry: {FIRST_CUE}, path: "name", value: "\"half")"#));
        assert!(!why.is_empty());
        assert_same(&text_of(&editor), SLICE, "the text");
        assert!(!editor.is_dirty());
        assert_eq!(editor.current().expect("a file").undo_label(), None);
        run(&mut editor, &dir, &type_name(TYPED_NAME));
        assert_same(&text_of(&editor), &typed(), "the text");
    }

    fn type_damage(digits: &[&str]) -> String {
        let mut script = format!(r#"Select(Some({HIT})), Begin("edit attack.damage"),"#);
        for value in digits {
            script += &format!(r#" SetValue(entry: {HIT}, path: "attack.damage", value: "{value}"),"#);
        }
        script
    }

    #[test]
    fn a_number_typed_in_the_inspector_is_one_step_of_undo() {
        let dir = TestDir::new("typed_number");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = editor(&dir, Some(&path));
        let (twelve, seventy) =
            (SLICE.replacen("damage: 6,", "damage: 12,", 1), SLICE.replacen("damage: 6,", "damage: 70,", 1));
        run(&mut editor, &dir, &type_damage(&["1", "12"]));
        assert_same(&text_of(&editor), &twelve, "it lands as it's typed");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), SLICE, "one undo takes back all of it");
        assert!(!editor.is_dirty());
        assert_eq!(editor.current().expect("a file").undo_label(), None);

        run(
            &mut editor,
            &dir,
            &format!("{} End, {} End", type_damage(&["1", "12"]), type_damage(&["7", "70"])),
        );
        assert_same(&text_of(&editor), &seventy, "the second session");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), &twelve, "one undo, the second session");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), SLICE, "two, the first");

        run(&mut editor, &dir, &format!("{} End, {}", type_damage(&["1", "12"]), drag_window(5, 10)));
        assert_same(&text_of(&editor), &hand_edit(&twelve, "light_1", "to: 8,", "to: 10,"), "both landed");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), &twelve, "one undo, the drag");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), SLICE, "two, the number");
    }

    #[test]
    fn the_undo_button_takes_back_a_number_being_typed() {
        let dir = TestDir::new("typed_number_undo_button");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, &format!("{} Undo", type_damage(&["1", "12"])));
        assert_same(&text_of(&editor), SLICE, "one click");
    }

    #[test]
    fn escape_takes_back_a_number_being_typed() {
        let dir = TestDir::new("typed_number_escape");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, &format!("{} Cancel", type_damage(&["1", "12"])));
        assert_same(&text_of(&editor), SLICE, "the text");
        assert!(!editor.is_dirty());
        let file = editor.current().expect("a file");
        assert_eq!((file.undo_label(), file.redo_label()), (None, None), "and no step, either way");
    }

    #[test]
    fn saving_by_key_takes_what_is_being_typed() {
        let dir = TestDir::new("typed_key");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, &format!("{} SaveAndPush", type_name(TYPED_NAME)));
        assert_same(&file(&path), &typed(), "the file");
        assert_same(&text_of(&editor), &typed(), "the text");
        assert!(!editor.is_dirty());
    }

    #[test]
    fn saving_by_button_takes_what_is_being_typed() {
        let dir = TestDir::new("typed_button");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, &format!("{} SaveAndPush", type_name(TYPED_NAME)));
        assert_same(&file(&path), &typed(), "the file");
        assert!(!editor.is_dirty());
    }

    #[test]
    fn closing_while_typing_asks_first() {
        let dir = TestDir::new("typed_quit");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, &format!("{} Quit", type_name(TYPED_NAME)));
        assert!(!editor.may_quit(), "it would lose what's on the screen");
        run(&mut editor, &dir, "CancelQuit");
        assert!(!editor.may_quit());
        assert_same(&file(&path), SLICE, "nothing's saved by asking");
        run(&mut editor, &dir, "Quit, SaveAndQuit");
        assert!(editor.may_quit());
        assert_same(&file(&path), &typed(), "saved");

        let dir = TestDir::new("typed_quit_unsaved");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = self::editor(&dir, Some(&path));
        run(&mut editor, &dir, &format!("{} Quit, QuitWithoutSaving", type_name(TYPED_NAME)));
        assert!(editor.may_quit());
        assert_same(&file(&path), SLICE, "not saved");
    }

    /// A window's close isn't a command: it comes from the window, as the kittest says it.
    #[test]
    fn closing_a_window_that_cant_draw_saves_instead_of_asking() {
        let dir = TestDir::new("unseen_edits");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, &type_name(TYPED_NAME));
        editor.request_quit_unseen();
        assert!(editor.may_quit());
        assert_same(&file(&path), &typed(), "saved");

        let dir = TestDir::new("unseen_refused");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = self::editor(&dir, Some(&path));
        run(&mut editor, &dir, &type_name(TYPED_NAME));
        let elsewhere = SLICE.replacen("startup: 5", "startup: 6", 1);
        fs::write(&path, &elsewhere).expect("someone else's save");
        editor.request_quit_unseen();
        assert!(!editor.may_quit(), "it would lose someone's save, or these edits");
        draw(&mut editor);
        editor.request_quit_unseen();
        assert!(editor.may_quit(), "the second close is an answer");
        assert_same(&file(&path), &elsewhere, "the file");
    }

    #[test]
    fn one_close_that_sdl_says_twice_isnt_a_second_close() {
        let dir = TestDir::new("unseen_twice");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, &type_name(TYPED_NAME));
        let elsewhere = SLICE.replacen("startup: 5", "startup: 6", 1);
        fs::write(&path, &elsewhere).expect("someone else's save");
        editor.request_quit_unseen();
        editor.request_quit_unseen();
        assert!(!editor.may_quit(), "one click lost the edits");
        assert_same(&text_of(&editor), &typed(), "the edits");
        draw(&mut editor);
        editor.request_quit_unseen();
        editor.request_quit_unseen();
        assert!(editor.may_quit(), "the next click is the second close");
        assert_same(&file(&path), &elsewhere, "the file");
    }

    #[test]
    fn opening_another_document_takes_what_is_being_typed() {
        let dir = TestDir::new("typed_open");
        dir.write("Cargo.toml", "");
        let path = dir.write("content/slice.moves.ron", SLICE);
        dir.write("content/warrior.moves.ron", WARRIOR);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, &format!(r#"{} Open("content/warrior.moves.ron")"#, type_name(TYPED_NAME)));
        assert_eq!(editor.current().expect("a file").file_name(), "warrior.moves.ron");
        assert_same(&file(&path), SLICE, "nothing's written");
        assert!(editor.is_dirty());
        run(&mut editor, &dir, r#"Open("content/slice.moves.ron")"#);
        assert_same(&text_of(&editor), &typed(), "it went in");
        assert_eq!(editor.current().expect("a file").undo_label(), Some("edit name"));
    }

    /// Text the document can't read is refused where a script says it: nothing goes in, so nothing is held.
    #[test]
    fn text_the_document_cant_read_stays_where_it_was_typed() {
        let dir = TestDir::new("typed_refused");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, &format!("Select(Some({FIRST_CUE}))"));
        refused(&mut editor, &format!(r#"SetValue(entry: {FIRST_CUE}, path: "name", value: "\"half")"#));
        assert_same(&text_of(&editor), SLICE, "nothing went in");
        run(&mut editor, &dir, &format!("{} Undo", type_name(TYPED_NAME)));
        assert_same(&text_of(&editor), SLICE, "one step back");
        run(&mut editor, &dir, "DropTyped");
        assert!(!editor.is_dirty());
        assert_same(&file(&path), SLICE, "nothing was saved");
    }

    /// Undo with a value in its field the text won't have lets go of that alone, which a script says as `DropTyped`:
    /// the edit before it stays.
    #[test]
    fn a_command_waiting_on_a_refused_value_isnt_recorded() {
        let dir = TestDir::new("typed_waits");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, &format!("Select(Some({FIRST_CUE})), Nudge(1)"));
        let nudged = text_of(&editor);
        refused(&mut editor, &format!(r#"SetValue(entry: {FIRST_CUE}, path: "name", value: "\"half")"#));
        run(&mut editor, &dir, "DropTyped");
        assert_same(&text_of(&editor), &nudged, "the nudge stays");
    }

    /// The slice with a line out of the first move's cues.
    fn without_the_first_cue(text: &str) -> String {
        text.replacen("                    (name: \"swing_windup\", at: 0),\n", "", 1)
    }

    /// What's selected on the timeline is an entry, not a place in a list: a cue someone else puts ahead of it, or
    /// a move taken out ahead of its own, doesn't hand Delete another.
    #[test]
    fn a_timeline_selection_stays_on_its_entry_as_the_lists_shift() {
        let dir = TestDir::new("timeline_follow");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, &format!("Select(Some({FIRST_CUE}))"));
        let first = r#"(name: "swing_windup", at: 0),"#;
        let ahead =
            SLICE.replacen(first, &format!("(name: \"whoosh\", at: 0),\n                    {first}"), 1);
        fs::write(&path, &ahead).expect("someone else's save");
        editor.poll(100.0);
        assert_same(&text_of(&editor), &ahead, "taken from the disk");
        run(&mut editor, &dir, "Delete");
        assert_same(&text_of(&editor), &without_the_first_cue(&ahead), "the cue that was selected");
        assert!(editor.selected_entry().is_none());

        run(&mut editor, &dir, r#"SelectMove("light_2"), RemoveEntry("moves[0]")"#);
        assert_eq!(editor.selected_move_name(), Some("light_2"));
        run(&mut editor, &dir, "Undo");
        assert_eq!(editor.selected_move_name(), Some("light_2"));

        // The selected one itself taken out: nothing's selected, rather than what took its place.
        run(
            &mut editor,
            &dir,
            &format!(r#"SelectMove("light_1"), Select(Some({FIRST_CUE})), RemoveEntry("moves[0].cues[0]")"#),
        );
        assert!(editor.selected_entry().is_none());
    }

    /// The selected cue changed on disk and put after the next one: that one, now in its place, isn't selected.
    #[test]
    fn a_cue_moved_and_changed_on_disk_doesnt_leave_the_next_one_selected() {
        let dir = TestDir::new("timeline_reordered");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, &format!("Select(Some({FIRST_CUE}))"));
        let (first, next) = ("(name: \"swing_windup\", at: 0),", "(name: \"swing\", at: 5),");
        let between = "\n                    ";
        let sorted = SLICE.replacen(
            &format!("{first}{between}{next}"),
            &format!("{next}{between}(name: \"swing_windup\", at: 9),"),
            1,
        );
        assert_ne!(sorted, SLICE);
        fs::write(&path, &sorted).expect("someone else's save");
        editor.poll(100.0);
        assert_same(&text_of(&editor), &sorted, "taken from the disk");
        run(&mut editor, &dir, "Delete");
        assert_same(&text_of(&editor), &sorted, "the next cue is still there");
    }

    #[test]
    fn a_cue_deleted_in_the_middle_of_its_drag_takes_the_drag_with_it() {
        let dir = TestDir::new("drag_delete");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            &format!(
                r#"Select(Some({FIRST_CUE})), Begin("move cues swing_windup"),
                SetInstant(entry: {FIRST_CUE}, at: 2), Tick(2), Delete, End"#
            ),
        );
        assert_same(&text_of(&editor), &without_the_first_cue(SLICE), "the cue is gone, the other as it was");
    }

    #[test]
    fn a_cue_deleted_in_the_middle_of_its_drag_leaves_its_twin_alone() {
        let dir = TestDir::new("drag_delete_twin");
        let twins = SLICE.replacen(CUE_NAME, "\"swing\"", 1);
        let path = dir.write("slice.moves.ron", &twins);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            &format!(
                r#"Select(Some({FIRST_CUE})), Begin("move cues swing"), SetInstant(entry: {FIRST_CUE}, at: 5),
                Tick(5), Delete, End"#
            ),
        );
        let gone = twins.replacen("                    (name: \"swing\", at: 0),\n", "", 1);
        assert_same(&text_of(&editor), &gone, "one is gone, the other as it was");
    }

    #[test]
    fn a_move_redone_away_in_the_middle_of_a_phase_drag_takes_the_drag_with_it() {
        let dir = TestDir::new("phase_drag_redo");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, r#"RemoveEntry("moves[0]")"#);
        let without = text_of(&editor);
        run(
            &mut editor,
            &dir,
            r#"Undo, SelectMove("light_1"), Begin("move startup end of light_1"), Redo, End"#,
        );
        assert_same(&text_of(&editor), &without, "the move is gone, the next one as it is");
    }

    #[test]
    fn a_fields_typing_is_one_step_of_undo() {
        let dir = TestDir::new("typed_undo");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, &type_name(TYPED_NAME));
        assert_same(&text_of(&editor), &typed(), "taken when the field lets go");
        assert_eq!(editor.current().expect("a file").undo_label(), Some("edit name"));
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), SLICE, "one step");
        assert!(!editor.is_dirty());
        run(&mut editor, &dir, "Redo");
        assert_same(&text_of(&editor), &typed(), "and redo brings it back");
        run(&mut editor, &dir, &format!("Undo, {} Undo", type_name(TYPED_NAME)));
        assert_same(&text_of(&editor), SLICE, "the text");
        run(&mut editor, &dir, "Redo");
        assert_same(&text_of(&editor), &typed(), "and redo brings that back too");
    }

    #[test]
    fn a_change_on_disk_doesnt_land_under_what_is_being_typed() {
        let dir = TestDir::new("typed_disk");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, &type_name(TYPED_NAME));
        let elsewhere = SLICE.replacen("startup: 5", "startup: 6", 1);
        fs::write(&path, &elsewhere).expect("someone else's save");
        editor.poll(100.0);
        assert_same(&text_of(&editor), &typed(), "it isn't taken over what's on the screen");
        refused(&mut editor, "SaveAndPush");
        assert_same(&file(&path), &elsewhere, "nothing's lost");
        assert_same(&text_of(&editor), &typed(), "and neither is what was typed");
        assert!(editor.current().expect("a file").conflict().is_some());
    }

    /// In commands nothing's half typed: the name set again goes on the file's text after the first one has.
    #[test]
    fn mine_on_top_of_the_files_keeps_what_is_being_typed() {
        let again = "\"typed_again\"";
        let dir = TestDir::new("typed_on_top");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, &type_name(TYPED_NAME));
        let elsewhere = SLICE.replacen("startup: 5", "startup: 6", 1);
        fs::write(&path, &elsewhere).expect("someone else's save");
        refused(&mut editor, "SaveAndPush");
        assert!(editor.current().expect("a file").conflict().is_some());
        run(&mut editor, &dir, &format!("{} MineOnTop", type_name(again)));
        assert_same(&text_of(&editor), &elsewhere.replacen(CUE_NAME, again, 1), "both sides' edits");
        assert!(editor.current().expect("a file").conflict().is_none());
    }

    #[test]
    fn a_file_that_stopped_being_text_needs_saying_so_before_a_save() {
        let not_text = [0xff, 0xfe, 0x42];
        let dir = TestDir::new("not_text");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, &drag_window(5, 9));
        let edited = text_of(&editor);
        fs::write(&path, not_text).expect("someone else's save");
        refused(&mut editor, "SaveAndPush");
        assert_eq!(fs::read(&path).expect("the file"), not_text);
        refused(&mut editor, "TakeFile");
        run(&mut editor, &dir, "KeepMine");
        assert_eq!(fs::read(&path).expect("the file"), not_text, "not until the next save");
        run(&mut editor, &dir, "SaveAndPush");
        assert_same(&file(&path), &edited, "saved");
    }

    #[test]
    fn what_is_typed_lands_on_its_own_entry_when_its_row_goes() {
        let dir = TestDir::new("typed_row");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, &format!(r#"{} SelectMove("light_2")"#, type_name(TYPED_NAME)));
        assert_eq!(editor.selected_move_name(), Some("light_2"));
        assert_same(&text_of(&editor), &typed(), "the first move's cue");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), SLICE, "one step");

        run(&mut editor, &dir, &format!(r#"SelectMove("light_1"), {} Delete"#, type_name(TYPED_NAME)));
        let after = parse(&text_of(&editor));
        assert_eq!(after.moves[0].cues.len(), 1);
        assert_eq!(after.moves[0].cues[0].name, "swing", "the entry that was there, not the next one");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), &typed(), "the delete");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), SLICE, "and the name");

        run(&mut editor, &dir, &format!("{} {}", type_name(TYPED_NAME), drag_window(5, 9)));
        assert_same(&text_of(&editor), &hand_edit(&typed(), "light_1", "to: 8,", "to: 9,"), "both");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), &typed(), "the drag alone");
    }

    /// The slice's first cue moved to `at`, as the timeline says it, and saved and pushed.
    fn move_the_first_cue_and_save(at: u32) -> String {
        format!("SetInstant(entry: {FIRST_CUE}, at: {at}), Tick({at}), SaveAndPush,")
    }

    fn cue_at(at: u32) -> String {
        SLICE.replacen("(name: \"swing_windup\", at: 0)", &format!("(name: \"swing_windup\", at: {at})"), 1)
    }

    /// The device kittests' twins have no device: what they prove is what reaches the file.
    #[test]
    fn a_late_answer_doesnt_speak_for_newer_text() {
        let dir = TestDir::new("late_answer");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            &format!("{} {}", move_the_first_cue_and_save(1), move_the_first_cue_and_save(2)),
        );
        assert_same(&file(&path), &cue_at(2), "the file");
        assert!(!editor.problems().iter().any(|problem| problem.from_device));
    }

    #[test]
    fn saves_queued_are_all_waited_for() {
        let dir = TestDir::new("queued");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = editor(&dir, Some(&path));
        let saves: String = (1..=3).map(move_the_first_cue_and_save).collect();
        run(&mut editor, &dir, &format!("{saves} SaveAndPush, SaveAndPush"));
        assert_same(&file(&path), &cue_at(3), "the file");
    }

    #[test]
    fn another_document_starts_with_nothing_said_of_it() {
        let dir = TestDir::new("switching");
        let path = dir.write("slice.moves.ron", SLICE);
        dir.write("warrior.moves.ron", WARRIOR);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            &format!(
                r#"{} Open("warrior.moves.ron"), Open("slice.moves.ron"), {} Open("warrior.moves.ron")"#,
                move_the_first_cue_and_save(1),
                move_the_first_cue_and_save(2)
            ),
        );
        assert_eq!(editor.link().last_push(), None);
        assert!(!editor.problems().iter().any(|problem| problem.from_device));
        assert_same(&file(&path), &cue_at(2), "the file");
        assert_same(&text_of(&editor), WARRIOR, "the other");
    }

    #[test]
    fn another_device_starts_with_nothing_said_of_it() {
        let dir = TestDir::new("targets");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            &format!(r#"Link("127.0.0.1:10"), {} Link("127.0.0.1:9")"#, move_the_first_cue_and_save(1)),
        );
        assert_eq!(editor.link().last_push(), None);
        assert!(editor.link().attempts().is_empty());
        assert_same(&file(&path), &cue_at(1), "the file");
        refused(&mut editor, r#"Link("nowhere")"#);
    }

    #[test]
    fn a_device_that_restarts_starts_its_attempts_over() {
        let dir = TestDir::new("restart");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, r#"Link("127.0.0.1:10"), Link("127.0.0.1:9")"#);
        assert!(editor.link().attempts().is_empty());
        assert_same(&text_of(&editor), SLICE, "the text");
    }

    #[test]
    fn an_editor_that_stopped_has_its_unsaved_text_offered_back() {
        let dir = TestDir::new("journal");
        let path = dir.write("slice.moves.ron", SLICE);
        let journal = dir.0.join("journal");
        let keeping = |dir: &TestDir| {
            let mut editor = editor(dir, Some(&path));
            editor.keep_journal_at(&journal);
            editor
        };
        let mut first = keeping(&dir);
        run(&mut first, &dir, &drag_window(5, 9));
        let unsaved = text_of(&first);
        // Stopped with no quit: its journal isn't closed.
        drop(first);
        assert_same(&file(&path), SLICE, "nothing saved");

        let mut next = keeping(&dir);
        run(&mut next, &dir, r#"Recover("slice.moves.ron")"#);
        assert_same(&text_of(&next), &unsaved, "what wasn't saved");
        assert!(next.is_dirty());
        refused(&mut next, r#"Recover("slice.moves.ron")"#);
        run(&mut next, &dir, "Undo");
        assert_same(&text_of(&next), SLICE, "the drag is a step to undo");
        run(&mut next, &dir, "Redo");
        drop(next);

        let theirs = SLICE.replacen("startup: 5", "startup: 6", 1);
        fs::write(&path, &theirs).expect("someone else's save");
        let mut last = keeping(&dir);
        run(&mut last, &dir, r#"Recover("slice.moves.ron")"#);
        assert!(last.current().expect("a file").conflict().is_some());
        assert_same(&file(&path), &theirs, "not written over");
        run(&mut last, &dir, "MineOnTop");
        assert_same(
            &text_of(&last),
            &unsaved.replacen("startup: 5", "startup: 6", 1),
            "theirs, and the drag",
        );
        assert_same(&file(&path), &theirs, "until a save");
        drop(last);

        let mut gone = keeping(&dir);
        run(&mut gone, &dir, r#"DropRecovered("slice.moves.ron")"#);
        refused(&mut gone, r#"Recover("slice.moves.ron")"#);
        assert_same(&text_of(&gone), &theirs, "the file's");
        assert!(!gone.is_dirty());
    }

    /// The twin of the browser's kittest: "where used" lists the zone, which opens; nothing is placed.
    #[test]
    fn a_prefabs_row_drags_a_ghost_and_lists_where_its_used() {
        const ZONE: &str = r#"(
    type: "sapphire::zone::ZoneDocument",
    version: 3,
    data: (
        grid: (cell_size: 16.0),
        placements: [(id: "post", prefab: "2c0ce8b4-10c6-4cdd-b546-4249a9601188", at: (0.0, 0.0, 0.0))],
    ),
)
"#;
        let dir = TestDir::new("browser_place");
        let zone = dir.write("place.zone.ron", ZONE);
        dir.write("post.assembly.ron", "(\n    type: \"sapphire::pipeline::Assembly\",\n    version: 1,\n    data: (kits: {}, slots: [], surfaces: [], place: []),\n)\n");
        dir.write(
            "post.assembly.ron.meta",
            "(\n    type: \"sapphire::assets::AssetMeta\",\n    version: 1,\n    data: (\n        id: \"2c0ce8b4-10c6-4cdd-b546-4249a9601188\",\n        importer: Assembly(()),\n    ),\n)\n",
        );
        let mut editor = editor(&dir, Some(&zone));
        run(
            &mut editor,
            &dir,
            r#"Open("post.assembly.ron"), WhereUsed("2c0ce8b4-10c6-4cdd-b546-4249a9601188")"#,
        );
        let users: Vec<PathBuf> =
            editor.where_used().expect("listed").users.iter().map(|user| user.path.clone()).collect();
        assert_eq!(users.len(), 1, "{users:?}");
        assert!(users[0].ends_with("place.zone.ron"), "{users:?}");
        run(&mut editor, &dir, r#"Open("place.zone.ron")"#);
        assert_eq!(editor.current().expect("a file").file_name(), "place.zone.ron");
        assert_same(&text_of(&editor), ZONE, "nothing placed");
    }
}

mod panes {
    use super::*;

    #[test]
    fn opening_another_file_keeps_new_conflict_notices_for_the_previous_document() {
        let dir = TestDir::new("open_conflict");
        let path = dir.write("slice.moves.ron", SLICE);
        dir.write("hit_heavy.cue.ron", CUE);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, &drag_window(5, 9));
        fs::write(&path, SLICE.replacen("startup: 5", "startup: 6", 1)).expect("external change");
        let _ = editor.run(Command::Open(dir.0.join("hit_heavy.cue.ron")));
        assert!(
            editor.notice().is_some_and(
                |notice| notice.trouble && notice.text.contains("slice.moves.ron changed on disk")
            )
        );
        assert_same(&text_of(&editor), CUE, "the cue, opened");
    }

    #[test]
    fn a_refused_rename_uses_the_previous_slots_successful_preview() {
        let dir = TestDir::new("refused_rename");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = editor(&dir, Some(&path));
        let before = editor.preview_run().expect("run").clone();
        run(&mut editor, &dir, r#"SetProperty(path: "moves[\"light_1\"].name", value: "\"renamed\"")"#);
        assert!(!editor.problems().is_empty(), "neutral still names light_1");
        assert_eq!(editor.selected_move_name(), Some("renamed"));
        assert_eq!(editor.preview_run(), Some(&before));
        run(&mut editor, &dir, r#"SelectMove("skill")"#);
        assert_eq!(editor.preview_run().expect("another prior move").move_name, "skill");
        assert_same(
            &text_of(&editor),
            &SLICE.replacen("name: \"light_1\"", "name: \"renamed\"", 1),
            "the text",
        );
    }

    #[test]
    fn the_browser_opens_each_document_as_its_kind() {
        let dir = TestDir::new("browser");
        let path = dir.write("a/player.moves.ron", PLAYER);
        let cue = dir.write("a/hit_heavy.cue.ron", CUE);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, r#"Open("a/hit_heavy.cue.ron")"#);
        assert_eq!(editor.current().expect("a file").file_name(), "hit_heavy.cue.ron");
        assert_eq!(editor.selected_move_name(), Some("light_1"), "the timeline stays on the moves");
        assert_same(&text_of(&editor), CUE, "the cue");
        run(&mut editor, &dir, r#"RemoveEntry("play[0].of[0]"), Open("a/player.moves.ron")"#);
        assert_eq!(editor.current().expect("a file").file_name(), "player.moves.ron");
        assert!(editor.is_dirty(), "the cue's edit counts");
        assert_same(&file(&cue), CUE, "nothing's written");
    }

    #[test]
    fn an_edit_on_the_timeline_goes_to_its_document() {
        let dir = TestDir::new("back");
        let path = dir.write("player.moves.ron", PLAYER);
        dir.write("hit_heavy.cue.ron", CUE);
        let mut editor = editor(&dir, Some(&path));
        // What a recording says: the timeline's drag makes its document the current one first.
        run(
            &mut editor,
            &dir,
            &format!(r#"Open("hit_heavy.cue.ron"), Open("player.moves.ron"), {}"#, drag_window(7, 13)),
        );
        assert_eq!(editor.current().expect("a file").file_name(), "player.moves.ron");
        assert_ne!(text_of(&editor), PLAYER);
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), PLAYER, "the text");
    }

    #[test]
    fn the_browser_looks_on_a_timer_and_not_during_a_gesture() {
        let dir = TestDir::new("timer");
        let path = dir.write("player.moves.ron", PLAYER);
        let mut editor = editor(&dir, Some(&path));
        let scans = |editor: &Editor| editor.documents().stats().scans;
        dir.write("later.cue.ron", CUE);
        let before = scans(&editor);
        run(&mut editor, &dir, r#"Open("later.cue.ron")"#);
        assert_eq!(scans(&editor), before + 1, "a new ID takes one look");
        let before = scans(&editor);
        run(
            &mut editor,
            &dir,
            r#"Open("player.moves.ron"), Open("later.cue.ron"), Open("player.moves.ron")"#,
        );
        assert_eq!(scans(&editor), before, "both are known");

        run(&mut editor, &dir, &format!(r#"Begin("drag"), SetWindow(entry: {HIT}, from: 7, to: 13)"#));
        dir.write("during.cue.ron", CUE);
        let before = scans(&editor);
        editor.poll(1000.0);
        assert_eq!(scans(&editor), before, "no look during a gesture");
        run(&mut editor, &dir, "End");
        editor.poll(2000.0);
        // Ordered by the poll and walked off the frame's thread (M6 T12g): landed by the next, or here.
        editor.settle_roots();
        assert!(scans(&editor) > before, "the look comes once it's over");
        assert_same(&text_of(&editor), &hand_edit(PLAYER, "light_1", "to: 11,", "to: 13,"), "the drag");
    }

    #[test]
    fn a_look_that_finds_nothing_new_makes_no_listing_and_one_that_finds_a_file_lists_it() {
        let dir = TestDir::new("news");
        let path = dir.write("player.moves.ron", PLAYER);
        let mut editor = editor(&dir, Some(&path));
        draw(&mut editor);
        let scans = |editor: &Editor| editor.documents().stats().scans;
        // A look ordered by the poll, walked off the frame's thread and waited for: it found the same.
        let (before, looks) = (editor.work_done(), scans(&editor));
        editor.poll(6.0);
        assert!(editor.looking_at_roots(), "ordered, not walked here");
        editor.settle_roots();
        draw(&mut editor);
        let rested = editor.work_done().since(before);
        assert!(scans(&editor) > looks, "a look landed");
        assert_eq!((rested.listings_made, rested.roots_walked), (0, 0), "{rested:?}");

        // A new file: listed, the listing made once.
        let later = dir.write("later.cue.ron", CUE);
        let (before, looks) = (editor.work_done(), scans(&editor));
        // The next look is ordered 5 s after the last landed, or 100 times a slow walk's time: a poll far past both.
        editor.poll(1000.0);
        editor.settle_roots();
        draw(&mut editor);
        let found = editor.work_done().since(before);
        assert!(scans(&editor) > looks, "a look landed");
        assert!(editor.documents().sidecars().documents().any(|(path, _)| path == later), "it's in the look");
        assert_eq!((found.listings_made, found.roots_walked), (1, 0), "{found:?}");
    }

    #[test]
    fn a_copy_made_with_its_sidecar_says_so_once() {
        let dir = TestDir::new("copy");
        let path = dir.write("player.moves.ron", PLAYER);
        let mut editor = editor(&dir, Some(&path));
        let sidecar = fs::read_to_string(dir.0.join("player.moves.ron.meta")).expect("a sidecar");
        dir.write("copy.moves.ron", PLAYER);
        dir.write("copy.moves.ron.meta", &sidecar);
        poll_until(&mut editor, "the notice", |editor| {
            editor.notice().is_some_and(|notice| notice.text.contains("hold the same ID"))
        });
        assert_eq!(editor.current().expect("a file").file_name(), "player.moves.ron");
        run(&mut editor, &dir, r#"SetProperty(path: "moves[0].startup", value: "8")"#);
        assert_same(&text_of(&editor), &PLAYER.replacen("startup: 7,", "startup: 8,", 1), "still editable");
    }

    #[test]
    fn a_number_held_across_save_or_undo_restarts_one_step() {
        for boundary in ["Save", "Undo"] {
            let dir = TestDir::new("drag_boundary");
            let path = dir.write("hit_heavy.cue.ron", CUE);
            let mut editor = editor(&dir, Some(&path));
            run(
                &mut editor,
                &dir,
                r#"OpenPane(Properties), Begin("edit 0"),
                SetProperty(path: "volume_db[0]", value: "-2.80")"#,
            );
            run(&mut editor, &dir, boundary);
            let saved = text_of(&editor);
            assert_same(&saved, &file(&path), boundary);
            run(
                &mut editor,
                &dir,
                r#"Begin("edit 0"),
                SetProperty(path: "volume_db[0]", value: "-2.70"),
                SetProperty(path: "volume_db[0]", value: "-2.60"),
                SetProperty(path: "volume_db[0]", value: "-2.50"), End"#,
            );
            assert_ne!(text_of(&editor), saved);
            run(&mut editor, &dir, "Undo");
            assert_same(&text_of(&editor), &saved, "one step after the boundary");
        }
    }

    #[test]
    fn properties_edit_a_document_the_editor_knows_nothing_of() {
        let dir = TestDir::new("properties");
        let path = dir.write("hit_heavy.cue.ron", CUE);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, r#"OpenPane(Properties), SetProperty(path: "volume_db[0]", value: "2.00")"#);
        assert!(text_of(&editor).contains("volume_db: (2.00, -1.0)"), "{}", text_of(&editor));
        assert_eq!(editor.current().expect("a file").undo_label(), Some("edit 0"));
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), CUE, "the number, undone");

        run(&mut editor, &dir, r#"SetOption(path: "attenuation", on: false)"#);
        assert!(!text_of(&editor).contains("attenuation"), "{}", text_of(&editor));
        run(&mut editor, &dir, r#"Undo, PickVariant(path: "bus", variant: "Ambience")"#);
        assert!(text_of(&editor).contains("bus: Ambience,"), "{}", text_of(&editor));
        run(&mut editor, &dir, r#"Undo, RemoveEntry("play[0].of[0]")"#);
        assert!(!text_of(&editor).contains("777260c4") && text_of(&editor).contains("impactPunch_heavy_001"));
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), CUE, "all undone");

        refused(&mut editor, r#"AddEntry("play[0].of")"#);
        let first_sound = "\"777260c4-e322-4f49-9a56-69565c28b7a0\"";
        refused(
            &mut editor,
            &format!(r#"SetProperty(path: "play[0].of[0][0]", value: {:?})"#, format!("{first_sound}x")),
        );
        assert_same(&text_of(&editor), CUE, "nothing went in");
        assert!(!editor.is_dirty());
        let other = "\"11111111-2222-4333-8444-555555555555\"";
        run(&mut editor, &dir, &format!(r#"SetProperty(path: "play[0].of[0][0]", value: {other:?})"#));
        assert_same(&text_of(&editor), &CUE.replacen(first_sound, other, 1), "as typed");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), CUE, "the text");
    }

    /// A script's typing is `SetProperty`, in the document it's typed in; a field picked in another goes to that one.
    #[test]
    fn a_field_picked_elsewhere_while_typing_is_gone_to() {
        let dir = TestDir::new("typed_then_picked");
        let path = dir.write("hit_heavy.cue.ron", CUE);
        dir.write("player.moves.ron", PLAYER);
        let mut editor = editor(&dir, Some(&path));
        let (first_sound, other) =
            ("\"777260c4-e322-4f49-9a56-69565c28b7a0\"", "\"11111111-2222-4333-8444-555555555555\"");
        run(
            &mut editor,
            &dir,
            &format!(
                r#"SetProperty(path: "play[0].of[0][0]", value: {other:?}),
                SelectField((document: "player.moves.ron", path: "moves[0].startup"))"#
            ),
        );
        assert_eq!(editor.current().expect("a document").file_name(), "player.moves.ron");
        run(&mut editor, &dir, r#"Open("hit_heavy.cue.ron")"#);
        assert_same(&text_of(&editor), &CUE.replacen(first_sound, other, 1), "what was typed went in");
    }

    #[test]
    fn a_capture_of_the_panes_reads() {
        let dir = TestDir::new("capture");
        dir.write("hit_heavy.cue.ron", CUE);
        let path = dir.write("player.moves.ron", PLAYER);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, r#"Open("hit_heavy.cue.ron"), OpenPane(Properties)"#);
        sapphire_editor::cli::write_frame(&mut editor, 1400, 900, &dir.0.join("panes.png")).expect("drawn");
        assert_same(&text_of(&editor), CUE, "drawing edits nothing");
    }

    #[test]
    fn properties_add_an_entry_from_its_type() {
        let dir = TestDir::new("add");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, r#"AddEntry("moves")"#);
        assert_eq!(editor.notice(), None);
        assert_eq!(parse(&text_of(&editor)).moves.len(), parse(SLICE).moves.len() + 1);
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), SLICE, "the text");
    }

    #[test]
    fn undo_past_the_cap_says_so() {
        let dir = TestDir::new("cap");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = editor(&dir, Some(&path));
        let id = editor.current().expect("a file").id();
        editor.documents_mut().any_mut(id).expect("open").set_history_limit(600);
        let moves: String = (1..=9).map(|at| format!("SetInstant(entry: {FIRST_CUE}, at: {at}),")).collect();
        run(&mut editor, &dir, &moves);
        assert!(editor.documents().any(id).expect("open").forgotten() > 0, "the cap is low enough to test");
        while editor.current().expect("a file").undo_label().is_some() {
            run(&mut editor, &dir, "Undo");
        }
        let floor = text_of(&editor);
        assert_ne!(floor, SLICE, "what's older is gone");
        run(&mut editor, &dir, "Undo");
        assert!(editor.notice().is_some_and(|notice| notice.text.contains("nothing older to undo")));
        assert_eq!(text_of(&editor), floor, "and does nothing else");
        run(&mut editor, &dir, "Redo");
        assert_ne!(text_of(&editor), floor);
    }

    #[test]
    fn several_documents_with_edits_are_all_asked_about_and_saved() {
        let dir = TestDir::new("several");
        let path = dir.write("slice.moves.ron", SLICE);
        let cue = dir.write("hit_heavy.cue.ron", CUE);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            &format!(
                r#"SetInstant(entry: {FIRST_CUE}, at: 3), Open("hit_heavy.cue.ron"), RemoveEntry("play[0].of[0]"), Close, CancelClose"#
            ),
        );
        assert_eq!(editor.current().expect("a file").file_name(), "hit_heavy.cue.ron");
        run(&mut editor, &dir, "Close, CloseWithoutSaving");
        assert_eq!(editor.current().expect("a file").file_name(), "slice.moves.ron", "the moves are left");
        assert_same(&file(&cue), CUE, "not saved");
        run(&mut editor, &dir, r#"Open("hit_heavy.cue.ron")"#);
        assert_same(&text_of(&editor), CUE, "opened again from the file");
        run(&mut editor, &dir, r#"RemoveEntry("play[0].of[0]")"#);
        let less = text_of(&editor);
        run(&mut editor, &dir, "Quit");
        assert!(!editor.may_quit());
        run(&mut editor, &dir, "SaveAndQuit");
        assert!(editor.may_quit());
        assert_same(&file(&path), &ui_cue_at(3), "the moves");
        assert_same(&file(&cue), &less, "the cue");
    }

    #[test]
    fn a_quit_that_cant_save_one_saves_the_rest_and_stays() {
        let dir = TestDir::new("several_fail");
        let path = dir.write("slice.moves.ron", SLICE);
        let cue = dir.write("hit_heavy.cue.ron", CUE);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            &format!(
                r#"SetInstant(entry: {FIRST_CUE}, at: 3), Open("hit_heavy.cue.ron"), RemoveEntry("play[0].of[0]")"#
            ),
        );
        fs::write(&cue, "someone's").expect("a change on disk");
        run(&mut editor, &dir, "Quit");
        refused(&mut editor, "SaveAndQuit");
        assert!(!editor.may_quit());
        assert_same(&file(&path), &ui_cue_at(3), "the moves");
        assert_eq!(file(&cue), "someone's");
    }

    #[test]
    fn a_conflict_can_put_edits_back_on_the_files_text() {
        let dir = TestDir::new("rebase");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, &format!("SetInstant(entry: {FIRST_CUE}, at: 3)"));
        fs::write(&path, SLICE.replacen("damage: 6,", "damage: 9,", 1)).expect("someone's save");
        poll_until(&mut editor, "the conflict", |editor| {
            editor.current().is_some_and(|file| file.conflict().is_some())
        });
        run(&mut editor, &dir, "MineOnTop");
        let text = text_of(&editor);
        assert!(text.contains("damage: 9,"), "{text}");
        assert_eq!(parse(&text).moves[0].cues[0].at, 3);
        assert!(editor.current().expect("a file").conflict().is_none());
        assert!(editor.notice().is_some_and(|notice| notice.text.contains("1 edits went back")));
    }

    /// With no device, a cvar set goes nowhere and edits nothing.
    #[test]
    fn cvars_come_from_the_device_and_set_it() {
        let dir = TestDir::new("cvars");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            r#"OpenPane(Cvars), Cvar(name: "test.bright", value: "2.0"), Cvar(name: "test.fog", value: "false")"#,
        );
        assert_same(&text_of(&editor), SLICE, "a cvar edits no document");
    }

    #[test]
    fn cvars_with_no_device_say_so() {
        let dir = TestDir::new("cvars_none");
        let path = dir.write("slice.moves.ron", SLICE);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, "OpenPane(Cvars)");
        assert!(editor.shell().is_open(Pane::Cvars));
        assert!(editor.link().device().is_none());
        assert_same(&text_of(&editor), SLICE, "the text");
    }

    #[test]
    fn the_zone_pane_lists_placements_and_a_row_selects_one() {
        let dir = TestDir::new("zone");
        let path = dir.write("z/proving_ground.zone.ron", PROVING_GROUND);
        let mut editor = editor(&dir, Some(&path));
        assert_eq!(editor.selected_placement(), None);
        run(&mut editor, &dir, r#"SelectPlacement(Some("placement-2"))"#);
        assert_eq!(editor.selected_placement(), Some(2));
        assert_same(&text_of(&editor), PROVING_GROUND, "selecting edits nothing");
        run(&mut editor, &dir, "SelectPlacement(None)");
        assert_eq!(editor.selected_placement(), None);
    }

    /// The twin of the kittest, which counts the rows built: the pane lists a heading and 3,000 rows to scroll
    /// through, and one selects by its keyed path.
    #[test]
    fn the_zone_pane_builds_only_the_rows_that_show() {
        let dir = TestDir::new("crowded_zone");
        let instances: Vec<String> = (0..3000)
            .map(|at| format!(r#"(id: "instance-{at}", mesh: "f6dcae8b-5937-4299-ba5e-e2f026fc2762", at: ({at}.0, 0.0, 0.0))"#))
            .collect();
        let text = format!(
            r#"(type: "sapphire::zone::ZoneDocument", version: 3, data: (grid: (cell_size: 16.0), instances: [{}]))"#,
            instances.join(", ")
        );
        let path = dir.write("z/crowded.zone.ron", &text);
        let mut editor = editor(&dir, Some(&path));
        assert_eq!(editor.zone_objects().expect("reads").objects.len(), 3000);
        assert_eq!(editor.zone_rows(), Some(3001), "a heading and a row each");
        run(
            &mut editor,
            &dir,
            r#"SelectObjects([(document: "z/crowded.zone.ron", path: "instances[\"instance-1\"]")])"#,
        );
        let selected: Vec<String> = editor.selection().iter().map(|object| object.path.to_string()).collect();
        assert_eq!(selected, [r#"instances["instance-1"]"#]);
        assert_eq!(editor.selected_placement(), None, "an instance takes no gizmo");
    }

    const YARD_COLLIDERS: &str = r#"(
    type: "sapphire::colliders::ColliderDocument",
    version: 1,
    data: (
        colliders: [
            (name: "ground", shape: Box(half_extents: (24.0, 0.5, 24.0)), position: (0.0, -0.5, 0.0)),
            // The posts.
            (name: "post_a", shape: Box(half_extents: (0.5, 2.0, 0.5)), position: (-6.0, 2.0, -6.0)),
            (name: "post_b", shape: Box(half_extents: (0.5, 2.0, 0.5)), position: (6.35, 2.0, -6.0)),
        ],
    ),
)
"#;
    const YARD_COLLIDERS_META: &str = r#"(
    type: "sapphire::assets::AssetMeta",
    version: 1,
    data: (
        id: "0aec06e8-ef8a-4f60-8dce-1e159cc277fa",
        importer: Colliders(()),
    ),
)
"#;
    const YARD: &str = r#"(
    type: "sapphire::zone::ZoneDocument",
    version: 1,
    data: (
        grid: (cell_size: 16.0),
        placements: [
            (prefab: "1ff3290e-5fa9-4f61-b891-2ca6d76b285f", at: (-6.0, 0.0, -6.0), colliders: ["post_a"]),
            (prefab: "1ff3290e-5fa9-4f61-b891-2ca6d76b285f", at: (6.35, 0.0, -6.0), colliders: ["post_b"]),
            (prefab: "1ff3290e-5fa9-4f61-b891-2ca6d76b285f", at: (0.0, 0.0, 3.0)),
        ],
        colliders: Some("0aec06e8-ef8a-4f60-8dce-1e159cc277fa"),
    ),
)
"#;

    /// The kittest's press on the Moves list is `SelectMove`, and its arrow the timeline's `Tick`, with the zone still
    /// current.
    #[test]
    fn space_after_a_press_on_the_moves_list_with_a_zone_current() {
        let dir = TestDir::new("moves_list");
        let moves = dir.write("player.moves.ron", PLAYER);
        dir.write("z/every_kind.zone.ron", include_str!("zones/every_kind.zone.ron"));
        let mut editor = editor(&dir, Some(&moves));
        let name = parse(PLAYER).moves[1].name.clone();
        run(&mut editor, &dir, &format!(r#"Open("z/every_kind.zone.ron"), SelectMove({name:?}), Tick(1)"#));
        assert_eq!(editor.tick(), 1, "the playhead stepped");
        assert_eq!(editor.current().expect("a file").file_name(), "every_kind.zone.ron");
    }

    /// The kittest's keys with the zone current run nothing; its Delete with the post selected is `DeleteObjects`, and
    /// with the timeline pressed again, the timeline's `Delete`.
    #[test]
    fn the_timelines_keys_leave_its_moves_alone_while_a_zone_is_current() {
        let dir = TestDir::new("keys_zone");
        let moves = dir.write("player.moves.ron", PLAYER);
        dir.write("z/every_kind.zone.ron", include_str!("zones/every_kind.zone.ron"));
        let mut editor = editor(&dir, Some(&moves));
        run(&mut editor, &dir, &format!(r#"Select(Some({HIT})), Open("z/every_kind.zone.ron")"#));
        run(&mut editor, &dir, r#"SelectPlacement(Some("post")), DeleteObjects"#);
        assert_eq!(
            editor.current().expect("a file").file_name(),
            "every_kind.zone.ron",
            "the zone stays current"
        );
        assert!(!text_of(&editor).contains(r#"id: "post""#), "the post taken out");
        assert!(editor.selection().is_empty());
        let documents = editor.documents();
        let id = documents
            .ids()
            .find(|id| documents.path(*id).is_some_and(|path| path.ends_with("player.moves.ron")));
        let id = id.expect("open");
        let held = documents.any(id).expect("the moves");
        assert_same(held.text(), PLAYER, "the moves untouched");
        assert_eq!(held.history(), (0, 0), "no step of them");
        run(&mut editor, &dir, &format!("Select(Some({HIT})), Delete"));
        assert_eq!(
            editor.current().expect("a file").file_name(),
            "player.moves.ron",
            "the timeline's document"
        );
        assert_eq!(
            parse(&text_of(&editor)).moves[0].hitboxes.len() + 1,
            parse(PLAYER).moves[0].hitboxes.len()
        );
    }

    #[test]
    fn undo_button_takes_back_a_new_blank_and_its_sidecar() {
        let dir = TestDir::new("undo_blank");
        let mut editor = editor(&dir, Some(&dir.write("yard.zone.ron", YARD)));
        let path = dir.0.join("empty.colliders.ron");
        let sidecar = sapphire_document::identity::sidecar_path(&path);
        run(&mut editor, &dir, r#"New(kind: Colliders, path: "empty.colliders.ron")"#);
        assert!(path.exists() && sidecar.exists());
        run(&mut editor, &dir, "Undo");
        assert!(!path.exists() && !sidecar.exists());
    }

    #[test]
    fn the_browser_reopens_a_closed_pane_and_scrolls_to_the_last_user() {
        let dir = TestDir::new("browse_zone_users");
        for at in 0..46 {
            dir.write(&format!("place{at:02}.zone.ron"), YARD);
        }
        let mut editor = editor(&dir, Some(&dir.write("empty.colliders.ron", YARD_COLLIDERS)));
        run(&mut editor, &dir, r#"ClosePane(Zone), Open("place00.zone.ron")"#);
        assert!(editor.shell().is_open(Pane::Zone));
        run(&mut editor, &dir, r#"ClosePane(Zone), WhereUsed("1ff3290e-5fa9-4f61-b891-2ca6d76b285f")"#);
        assert_eq!(editor.where_used().expect("users").users.len(), 46);
        run(&mut editor, &dir, r#"Open("place45.zone.ron")"#);
        assert_eq!(editor.current().expect("last zone").file_name(), "place45.zone.ron");
        assert!(editor.shell().is_open(Pane::Zone));
    }

    // The Find field's local undo and redo have no document commands.
    #[test]
    fn undo_in_find_edits_the_filter_and_leaves_the_document_alone() {
        let dir = TestDir::new("find_history");
        let mut editor = editor(&dir, Some(&dir.write("yard.zone.ron", YARD)));
        run(&mut editor, &dir, r#"SetProperty(path: "grid.cell_size", value: "32.0")"#);
        let edited = text_of(&editor);
        assert_ne!(edited, YARD);
        draw(&mut editor);
        assert_eq!(text_of(&editor), edited);
        run(&mut editor, &dir, "Undo");
        assert_eq!(text_of(&editor), YARD);
    }

    #[test]
    fn clicking_an_unindexed_document_clears_the_previous_where_used_target() {
        let dir = TestDir::new("unindexed_pick");
        let path = dir.write("yard.zone.ron", YARD);
        dir.write("empty.colliders.ron", YARD_COLLIDERS);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, r#"Open("yard.zone.ron"), Open("empty.colliders.ron")"#);
        assert_eq!(editor.current().expect("colliders").file_name(), "empty.colliders.ron");
        assert!(editor.where_used().is_none());
    }

    #[test]
    fn typing_in_a_shared_field_goes_to_its_document() {
        let dir = TestDir::new("shared_typed_elsewhere");
        let path = dir.write("yard.zone.ron", YARD);
        dir.write("yard.colliders.ron", YARD_COLLIDERS);
        dir.write("yard.colliders.ron.meta", YARD_COLLIDERS_META);
        dir.write("hit_heavy.cue.ron", CUE);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            r#"SelectObjects([
            (document: "yard.zone.ron", path: "placements[0]"),
            (document: "yard.zone.ron", path: "placements[1]"),
        ]), Open("hit_heavy.cue.ron"), Open("yard.zone.ron"), SetShared(path: "at[1]", value: "9.0")"#,
        );
        assert_eq!(editor.current().expect("a document").file_name(), "yard.zone.ron");
        assert!(text_of(&editor).contains("(-6.0, 9.0, -6.0)"));
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), YARD, "undone");
    }

    #[test]
    fn clicking_another_placement_commits_shared_typing_before_selecting_it() {
        let dir = TestDir::new("shared_click");
        let path = dir.write("y/yard.zone.ron", YARD);
        let colliders = dir.write("y/yard.colliders.ron", YARD_COLLIDERS);
        dir.write("y/yard.colliders.ron.meta", YARD_COLLIDERS_META);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            r#"SelectObjects([
            (document: "y/yard.zone.ron", path: "placements[0]"),
            (document: "y/yard.zone.ron", path: "placements[1]"),
        ])"#,
        );
        refused(&mut editor, r#"SetShared(path: "at[1]", value: "bad")"#);
        assert_eq!(editor.selected_placements(), [0, 1]);
        run(
            &mut editor,
            &dir,
            r#"SetShared(path: "at[1]", value: "9.0"),
            SelectObjects([(document: "y/yard.zone.ron", path: "placements[2]")])"#,
        );
        assert_eq!(editor.selected_placements(), [2]);
        let raised = text_of(&editor);
        assert!(raised.contains("(-6.0, 9.0, -6.0)") && raised.contains("(6.35, 9.0, -6.0)"));
        assert!(raised.contains("(0.0, 0.0, 3.0)"));
        run(&mut editor, &dir, "Undo, Save");
        assert_eq!(file(&path), YARD);
        assert_eq!(file(&colliders), YARD_COLLIDERS);
    }

    #[test]
    fn three_placements_selected_take_one_edit_and_one_undo() {
        let dir = TestDir::new("three_placements");
        let path = dir.write("y/yard.zone.ron", YARD);
        let colliders = dir.write("y/yard.colliders.ron", YARD_COLLIDERS);
        dir.write("y/yard.colliders.ron.meta", YARD_COLLIDERS_META);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            r#"SelectObjects([
                (document: "y/yard.zone.ron", path: "placements[0]"),
                (document: "y/yard.zone.ron", path: "placements[1]"),
                (document: "y/yard.zone.ron", path: "placements[2]"),
            ]),
            SetShared(path: "at[1]", value: "1.0"),
            Save"#,
        );
        assert_eq!(editor.selected_placements(), [0, 1, 2]);
        let raised = file(&path);
        for at in ["(-6.0, 1.0, -6.0)", "(6.35, 1.0, -6.0)", "(0.0, 1.0, 3.0)"] {
            assert!(raised.contains(at), "{at} in {raised}");
        }
        // A save of the zone alone writes the colliders it moved too, or the cook would refuse what it wrote.
        let moved = file(&colliders);
        assert!(moved.contains("position: (-6.0, 3.0, -6.0)"), "{moved}");
        assert!(moved.contains("position: (6.35, 3.0, -6.0)"), "{moved}");
        assert!(moved.contains("// The posts."), "its comments stay");
        run(&mut editor, &dir, "Undo, Save");
        assert_same(&file(&path), YARD, "one undo for the three");
        assert_same(&file(&colliders), YARD_COLLIDERS, "and their colliders");
        let ninth = format!(
            r#"SelectObjects([(document: {:?}, path: "placements[9]")])"#,
            path.display().to_string()
        );
        assert!(refused(&mut editor, &ninth).contains("nothing at"), "{}", refused(&mut editor, &ninth));
        let high = refused(&mut editor, r#"SetShared(path: "at[1]", value: "\"high\"")"#);
        assert!(high.contains("Expected float"), "{high}");
        assert_same(&file(&path), YARD, "a refused edit moves nothing");
    }

    #[test]
    fn the_sequencer_plays_and_scrubs_its_playhead() {
        let dir = TestDir::new("sequencer");
        let path = dir.write("s/square_look.timeline.ron", SQUARE_LOOK);
        let mut editor = editor(&dir, Some(&path));
        assert_eq!(editor.playhead(), Some(0));
        run(&mut editor, &dir, "PlayTimeline, PauseTimeline, Scrub(120)");
        assert_eq!(editor.playhead(), Some(120), "the middle of four seconds");
        assert_same(&text_of(&editor), SQUARE_LOOK, "scrubbing edits nothing");
    }

    #[test]
    fn timeline_playback_pauses_when_the_current_document_changes() {
        let dir = TestDir::new("pause_timeline");
        let first = dir.write("s/first.timeline.ron", SQUARE_LOOK);
        dir.write("s/second.timeline.ron", SQUARE_LOOK);
        dir.write("s/other.cue.ron", CUE);
        let mut editor = editor(&dir, Some(&first));
        run(&mut editor, &dir, r#"PlayTimeline, Open("s/second.timeline.ron")"#);
        draw(&mut editor);
        assert_eq!(editor.playhead(), Some(0));
        run(
            &mut editor,
            &dir,
            r#"Scrub(90), PlayTimeline, Open("s/other.cue.ron"), Open("s/second.timeline.ron")"#,
        );
        run(&mut editor, &dir, r#"Open("s/first.timeline.ron"), PlayTimeline, Close"#);
        assert_eq!(editor.playhead(), Some(90));
    }

    #[test]
    fn a_failed_timeline_cook_stops_the_clock_until_play_is_requested_again() {
        let dir = TestDir::new("sequencer_pause");
        let path = dir.write("s/square_look.timeline.ron", SQUARE_LOOK);
        let mut editor = editor(&dir, Some(&path));
        let ctx = egui::Context::default();
        let frame = |editor: &mut Editor, now| {
            ctx.run_ui(capture::raw_input(1400, 900, now), |ui| editor.ui(ui)).textures_delta.clear();
            editor.playhead().expect("a timeline")
        };
        assert_eq!(frame(&mut editor, 0.0), 0);
        run(&mut editor, &dir, "PlayTimeline");
        assert_eq!(frame(&mut editor, 0.25), 15);
        run(&mut editor, &dir, r#"SetProperty(path: "length", value: "3.8")"#);
        assert_eq!(frame(&mut editor, 0.5), 15);
        assert_eq!(frame(&mut editor, 0.75), 15);
        assert!(refused(&mut editor, "PlayTimeline").contains("doesn't cook"));
        run(&mut editor, &dir, "Undo");
        assert_eq!(frame(&mut editor, 1.0), 15);
        run(&mut editor, &dir, "PlayTimeline");
        assert_eq!(frame(&mut editor, 1.25), 30);
    }

    #[test]
    fn a_key_dragged_in_the_sequencer_writes_its_time_alone() {
        let dir = TestDir::new("sequencer_drag");
        let path = dir.write("s/square_look.timeline.ron", SQUARE_LOOK);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            r#"Begin("move a key"), MoveKey(key: (lane: Post(Exposure), index: 1), to: 80), MoveKey(key: (lane: Post(Exposure), index: 1), to: 90), End"#,
        );
        let moved = SQUARE_LOOK.replacen("(at: 1.0, value: -0.35)", "(at: 1.5, value: -0.35)", 1);
        assert_same(&text_of(&editor), &moved, "the exposure's second key, at frame 90");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), SQUARE_LOOK, "one undo for the drag");
    }

    #[test]
    fn a_key_is_added_at_the_playhead_and_removed() {
        let dir = TestDir::new("sequencer_add");
        let path = dir.write("s/square_look.timeline.ron", SQUARE_LOOK);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, "Scrub(150), AddKey(lane: Post(Exposure), name: None, at: 150)");
        let added = SQUARE_LOOK.replacen(
            "(at: 1.0, value: -0.35), ",
            "(at: 1.0, value: -0.35), (at: 2.5, value: -0.35, ease: Linear), ",
            1,
        );
        assert_same(&text_of(&editor), &added, "the exposure it holds at 2.5 s");
        run(&mut editor, &dir, "RemoveKey((lane: Post(Exposure), index: 2))");
        assert_same(&text_of(&editor), SQUARE_LOOK, "and gone again");
    }

    /// The smile's curve with a key at 2.0 s between its two of 0.8, holding 0.8, at `at` and arrived at by `ease`.
    fn smile_keyed(at: &str, ease: &str) -> String {
        FACE_LANE.replacen(
            "(at: 1.0, value: 0.8, ease: Smooth), ",
            &format!("(at: 1.0, value: 0.8, ease: Smooth), (at: {at}, value: 0.8, ease: {ease}), "),
            1,
        )
    }

    #[test]
    fn adding_to_an_existing_curve_by_name_selects_the_inserted_key() {
        use sapphire_editor::sequence::{KeyRef, Lane};

        let dir = TestDir::new("face_selection");
        let path = dir.write("s/face_lane.timeline.ron", FACE_LANE);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, r#"AddKey(lane: Curves("hero"), name: Some("happy"), at: 120)"#);
        let key = editor.selected_key().expect("the new key").clone();
        assert_eq!(key, KeyRef { lane: Lane::Curve("hero".into(), "happy".into()), index: 2 });
        editor.run(Command::RemoveKey(key)).expect("immediate removal");
        assert_same(&text_of(&editor), FACE_LANE, "the original keys remain");
    }

    #[test]
    fn a_face_curve_key_is_added_dragged_and_eased() {
        let dir = TestDir::new("face_curve");
        let path = dir.write("s/face_lane.timeline.ron", FACE_LANE);
        let mut editor = editor(&dir, Some(&path));
        let key = r#"(lane: Curve("hero", "happy"), index: 2)"#;
        run(&mut editor, &dir, r#"Scrub(120), AddKey(lane: Curve("hero", "happy"), name: None, at: 120)"#);
        assert_same(&text_of(&editor), &smile_keyed("2.0", "Linear"), "the 0.8 the smile holds at 2 s");
        run(
            &mut editor,
            &dir,
            &format!(
                r#"Begin("move a key"), MoveKey(key: {key}, to: 140), MoveKey(key: {key}, to: 150), End"#
            ),
        );
        assert_same(&text_of(&editor), &smile_keyed("2.5", "Linear"), "dragged to frame 150");
        run(
            &mut editor,
            &dir,
            r#"SetProperty(path: "characters[0].curves[0].keys[2].ease", value: "Smooth")"#,
        );
        assert_same(&text_of(&editor), &smile_keyed("2.5", "Smooth"), "its ease alone");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), &smile_keyed("2.5", "Linear"), "one undo for the ease");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), &smile_keyed("2.0", "Linear"), "one for the drag");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), FACE_LANE, "and one for the key");
    }

    #[test]
    fn a_face_curve_is_started_and_a_face_clip_placed() {
        let dir = TestDir::new("face_clip");
        let path = dir.write("s/face_lane.timeline.ron", FACE_LANE);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, r#"Scrub(30), AddKey(lane: Curves("hero"), name: Some("sad"), at: 30)"#);
        let sad = FACE_LANE.replacen(
            "keys: [(at: 2.0, value: 0.0), (at: 2.25, value: 1.0), (at: 2.5, value: 0.0)]),",
            "keys: [(at: 2.0, value: 0.0), (at: 2.25, value: 1.0), (at: 2.5, value: 0.0)]),\n                    (\n                        expression: \"sad\",\n                        keys: [\n                            (\n                                at: 0.5,\n                                value: 1.0,\n                                ease: Linear,\n                            ),\n                            (\n                                at: 2.5,\n                                value: 1.0,\n                                ease: Linear,\n                            ),\n                        ],\n                    ),",
            1,
        );
        assert_same(&text_of(&editor), &sad, "a curve of two keys, at full weight");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), FACE_LANE, "one undo");
        run(&mut editor, &dir, r#"AddKey(lane: FaceClips("hero"), name: Some("smirk"), at: 30)"#);
        let placed = FACE_LANE.replacen(
            "face_clips: [(clip: \"wince\"",
            "face_clips: [(clip: \"smirk\", from: 0.5, to: 1.5), (clip: \"wince\"",
            1,
        );
        assert_same(&text_of(&editor), &placed, "up to the wince at 1.5 s");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), FACE_LANE, "one undo");
    }

    /// M7 Q1: a hold is started by its name and its people, dragged whole and removed, each one undo and each
    /// written where it is in the text alone.
    #[test]
    fn a_hold_is_started_dragged_and_removed() {
        let dir = TestDir::new("holds");
        let path = dir.write("s/holds.timeline.ron", HOLDS);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, r#"AddKey(lane: Holds, name: Some("hug: child, guest"), at: 150)"#);
        let document = sapphire_timeline::TimelineDocument::from_ron(&text_of(&editor)).expect("it reads on");
        let hug = &document.holds[2];
        assert_eq!((hug.hold.as_str(), &hug.who[..]), ("hug", &["child".to_owned(), "guest".to_owned()][..]));
        assert_eq!((hug.from, hug.to), (2.5, 4.5), "among the others by when it begins");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), HOLDS, "one undo");

        let shoulder = r#"(lane: Hold("hand_on_shoulder", ["guest", "child"]), index: 1)"#;
        run(&mut editor, &dir, &format!("MoveKey(key: {shoulder}, to: 90)"));
        let dragged = HOLDS.replacen("from: 2.0, to: 5.0", "from: 1.5, to: 4.5", 1);
        assert_same(&text_of(&editor), &dragged, "both its ends, and nothing else");
        run(&mut editor, &dir, &format!("Undo, RemoveKey({shoulder})"));
        let line =
            "            (hold: \"hand_on_shoulder\", who: [\"guest\", \"child\"], from: 2.0, to: 5.0),\n";
        assert_same(&text_of(&editor), &HOLDS.replacen(line, "", 1), "gone with its line");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), HOLDS, "one undo");
    }

    #[test]
    fn a_drag_held_through_an_undo_or_a_save_keeps_one_step_for_the_rest() {
        let dir = TestDir::new("sequencer_drag_undo");
        let path = dir.write("s/square_look.timeline.ron", SQUARE_LOOK);
        let mut editor = editor(&dir, Some(&path));
        let moved = SQUARE_LOOK.replacen("(at: 1.0, value: -0.35)", "(at: 1.5, value: -0.35)", 1);
        let key = "(lane: Post(Exposure), index: 1)";
        let drag = |between: &str| {
            format!(
                r#"Begin("move a key"), MoveKey(key: {key}, to: 70), {between}, Begin("move a key"), MoveKey(key: {key}, to: 80), MoveKey(key: {key}, to: 90), End"#
            )
        };
        run(&mut editor, &dir, &drag("Undo"));
        assert_same(&text_of(&editor), &moved, "the key where it was let go");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), SQUARE_LOOK, "one undo for the drag after the undo");
        run(&mut editor, &dir, &drag("Save"));
        run(&mut editor, &dir, "Undo");
        assert_same(
            &text_of(&editor),
            &SQUARE_LOOK.replacen("(at: 1.0, value: -0.35)", "(at: 1.1666666, value: -0.35)", 1),
            "saved at frame 70",
        );
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), SQUARE_LOOK, "one undo for the drag up to the save");
    }

    #[test]
    fn a_key_added_after_play_and_pause_is_recorded_at_its_frame() {
        let dir = TestDir::new("sequencer_add_recorded");
        let path = dir.write("s/square_look.timeline.ron", SQUARE_LOOK);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            "PlayTimeline, PauseTimeline, AddKey(lane: Post(Exposure), name: None, at: 150)",
        );
        let added = SQUARE_LOOK.replacen(
            "(at: 1.0, value: -0.35), ",
            "(at: 1.0, value: -0.35), (at: 2.5, value: -0.35, ease: Linear), ",
            1,
        );
        assert_same(&text_of(&editor), &added, "at the frame it carries, wherever the playhead is");
    }

    #[test]
    fn a_key_held_as_its_timeline_goes_ends_its_drag() {
        let dir = TestDir::new("sequencer_drag_away");
        dir.write("a/hit_heavy.cue.ron", CUE);
        let path = dir.write("s/square_look.timeline.ron", SQUARE_LOOK);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            r#"Begin("move a key"), MoveKey(key: (lane: Post(Exposure), index: 1), to: 75), End, Open("a/hit_heavy.cue.ron"), Open("s/square_look.timeline.ron"), Undo"#,
        );
        assert_same(&text_of(&editor), SQUARE_LOOK, "one undo for what it moved");
    }

    /// A zone's timeline plays in the fight of the first zone scenario that lists it, or another that does when
    /// picked (M6 T16b); one no zone's scenario lists plays on the square, and a pick of another is refused.
    #[test]
    fn a_zones_timeline_plays_in_the_fight_of_a_scenario_that_lists_it() {
        let dir = TestDir::new("sequencer_zone_fight");
        let path = dir.write("content/zones/lantern_ward/court_gate.timeline.ron", COURT_GATE);
        let mut editor = editor(&dir, Some(&path));
        assert_eq!(editor.timeline_fights(), Some(("ward-court", vec!["ward-court", "ward-run"])));
        run(&mut editor, &dir, r#"TimelineFight("ward-run")"#);
        assert_eq!(editor.timeline_fights().map(|(picked, _)| picked), Some("ward-run"));
        let arena = refused(&mut editor, r#"TimelineFight("arena")"#);
        assert!(arena.contains("ward-court, ward-run do"), "{arena}");
        assert_same(&text_of(&editor), COURT_GATE, "picking a fight edits nothing");

        let square = dir.write("s/square_look.timeline.ron", SQUARE_LOOK);
        let mut editor = self::editor(&dir, Some(&square));
        assert_eq!(editor.timeline_fights(), None);
        let none = refused(&mut editor, r#"TimelineFight("ward-court")"#);
        assert!(none.contains("plays on the square"), "{none}");
    }

    /// Piloting and safe frames are the view's, and edit nothing; a camera key from view on a key writes its eye,
    /// look-at and field of view, a number at a time, keeping its roll and ease, and between keys adds one; each is
    /// one undo, back to the bytes (M6 T16b).
    #[test]
    fn a_camera_key_from_view_writes_the_view_and_is_one_undo() {
        let dir = TestDir::new("sequencer_key_from_view");
        let path = dir.write("content/zones/lantern_ward/court_gate.timeline.ron", COURT_GATE);
        let mut editor = editor(&dir, Some(&path));
        let refused_pilot = refused(&mut self::editor(&dir, None), "PilotCamera(true)");
        assert!(refused_pilot.contains("no timeline"), "{refused_pilot}");
        run(&mut editor, &dir, "PilotCamera(true), SafeFrames(true), Scrub(150)");
        assert!(editor.piloting() && editor.safe_frames());
        assert_same(&text_of(&editor), COURT_GATE, "the view edits nothing");
        let view = "(eye: (0.5, 1.5, -80.0), look_at: (0.0, 1.8, -89.0), fov_degrees: 35.0)";
        run(&mut editor, &dir, &format!("KeyFromView(view: {view}, at: 150)"));
        let keyed = COURT_GATE.replacen(
            "eye: (1.9, 1.3, -84.6), look_at: (0.0, 1.85, -89.5), roll_degrees: -3.0, fov_degrees: 36.0",
            "eye: (0.5, 1.5, -80.0), look_at: (0.0, 1.8, -89.0), roll_degrees: -3.0, fov_degrees: 35.0",
            1,
        );
        assert_same(&text_of(&editor), &keyed, "the key at 2.5 s takes the view");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), COURT_GATE, "one undo");

        run(&mut editor, &dir, &format!("KeyFromView(view: {view}, at: 200), Save"));
        let added = file(&path);
        let value = sapphire_timeline::TimelineDocument::from_ron(&added).expect("it reads");
        let keys = &value.camera.as_ref().expect("a camera").keys;
        assert_eq!(keys.len(), 9, "a key added");
        assert_eq!((keys[3].at, keys[3].eye, keys[3].fov_degrees), (200.0 / 60.0, [0.5, 1.5, -80.0], 35.0));
        assert!(
            (-4.0..-3.0).contains(&keys[3].roll_degrees),
            "the roll the lane holds there: {}",
            keys[3].roll_degrees
        );
        run(&mut editor, &dir, "Undo, Save, PilotCamera(false), SafeFrames(false)");
        assert_same(&file(&path), COURT_GATE, "one undo, saved");
        assert!(!editor.piloting() && !editor.safe_frames());
    }

    /// The script twin of a camera key's target held as its timeline goes (M6 T16b): the drag's `SetProperty`s on
    /// the court gate, another timeline opened with the button down, and the `End` the pane then sends. The other
    /// timeline's text is unchanged, and the gate's drag is one undo.
    #[test]
    fn a_target_held_as_its_timeline_goes_ends_its_drag() {
        use sapphire_editor::sequence::Target;
        use sapphire_timeline::TimelineDocument;

        let dir = TestDir::new("sequencer_target_away");
        let path = dir.write("content/zones/lantern_ward/court_gate.timeline.ron", COURT_GATE);
        dir.write("s/square_look.timeline.ron", SQUARE_LOOK);
        let mut editor = editor(&dir, Some(&path));
        let document = TimelineDocument::from_ron(COURT_GATE).expect("it reads");
        let key = &document.camera.as_ref().expect("a camera track").keys[1];
        let to = [key.look_at[0], key.look_at[1] + 0.4, key.look_at[2]];
        let writes: Vec<String> = Target::LookAt
            .writes(key, 1, to)
            .iter()
            .map(|(path, value)| format!(r#"SetProperty(path: "{path}", value: "{value}")"#))
            .collect();
        assert_eq!(writes.len(), 1, "{writes:?}");
        run(
            &mut editor,
            &dir,
            &format!(r#"PilotCamera(true), Begin("move a camera key's target"), {}"#, writes[0]),
        );
        let moved = text_of(&editor);
        assert_ne!(moved, COURT_GATE, "the drag wrote");
        run(&mut editor, &dir, r#"Open("s/square_look.timeline.ron"), End"#);
        assert_same(&text_of(&editor), SQUARE_LOOK, "nothing of the drag reaches the other timeline");
        run(&mut editor, &dir, r#"Open("content/zones/lantern_ward/court_gate.timeline.ron")"#);
        assert!(!editor.current().expect("the gate").in_gesture(), "its gesture closed as it went");
        assert_same(&text_of(&editor), &moved, "what it moved stays");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), COURT_GATE, "one undo for what it moved");
    }

    /// The script twins of a drag of a camera key's targets in the viewport (M6 T16b): each step's `SetProperty`s
    /// are what the drag writes (`Target::writes`, from the key as it reads then), on its field alone, and the
    /// gesture is one undo. A focus's distance pulled behind the eye is held 5 cm in front of it, and the timeline
    /// still checks and cooks.
    #[test]
    fn a_camera_keys_targets_dragged_are_each_one_undo_on_their_field() {
        use sapphire_editor::sequence::Target;
        use sapphire_timeline::TimelineDocument;

        let dir = TestDir::new("sequencer_targets");
        let focused = SQUARE_LOOK
            .replacen(
                "look_at: (3.2, 1.2, 5.0), fov_degrees: 40.0)",
                "look_at: (3.2, 1.2, 5.0), fov_degrees: 40.0, focus: Some((on: Point((3.0, 1.2, 5.0)), sharp: 0.3, near: 1.0, far: 6.0, blur: 0.01)))",
                1,
            )
            .replacen(
                "fov_degrees: 32.0, ease: Smooth)",
                "fov_degrees: 32.0, ease: Smooth, focus: Some((on: Distance(4.0), sharp: 0.3, near: 1.0, far: 6.0, blur: 0.01)))",
                1,
            );
        assert_ne!(focused, SQUARE_LOOK);
        let path = dir.write("s/square_look.timeline.ron", &focused);
        let mut editor = editor(&dir, Some(&path));
        let drags = [
            (
                Target::LookAt,
                0,
                [[3.0, 1.2, 5.0], [2.75, 1.2, 5.0]],
                (
                    "look_at: (3.2, 1.2, 5.0), fov_degrees: 40.0",
                    "look_at: (2.75, 1.2, 5.0), fov_degrees: 40.0",
                ),
            ),
            (
                Target::FocusPoint,
                0,
                [[3.0, 1.5, 5.0], [3.0, 1.75, 5.0]],
                ("Point((3.0, 1.2, 5.0))", "Point((3.0, 1.75, 5.0))"),
            ),
            (Target::FocusDistance, 1, [[4.5; 3], [5.25; 3]], ("Distance(4.0)", "Distance(5.25)")),
            (Target::FocusDistance, 1, [[1.0; 3], [-3.0; 3]], ("Distance(4.0)", "Distance(0.05)")),
        ];
        for (target, index, steps, (from, to)) in drags {
            run(&mut editor, &dir, r#"Begin("move a camera key's target")"#);
            for step in steps {
                // As the drag does: what it writes is from the key as the document reads at that step.
                let document = TimelineDocument::from_ron(&text_of(&editor)).expect("it reads");
                let key = &document.camera.as_ref().expect("a camera track").keys[index];
                let writes = target.writes(key, index, step);
                assert!(!writes.is_empty(), "{target:?} to {step:?} writes");
                let script: Vec<String> = writes
                    .iter()
                    .map(|(path, value)| format!(r#"SetProperty(path: "{path}", value: "{value}")"#))
                    .collect();
                run(&mut editor, &dir, &script.join(", "));
            }
            run(&mut editor, &dir, "End");
            let text = text_of(&editor);
            assert_same(&text, &focused.replacen(from, to, 1), to);
            let document = TimelineDocument::from_ron(&text).expect("it reads");
            document.check().expect("it checks");
            document.cook().expect("it cooks");
            run(&mut editor, &dir, "Undo");
            assert_same(&text_of(&editor), &focused, "one undo");
        }
    }

    #[test]
    fn the_screen_pane_lists_its_paths_and_picks_an_aspect() {
        let dir = TestDir::new("screen");
        let path = dir.write("u/character.ui.ron", CHARACTER_SCREEN);
        dir.write("u/character.ui.ron.meta", CHARACTER_SCREEN_META);
        dir.write("u/character.model.ron", CHARACTER_MODEL);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            r#"Aspect(Standard), Language("ja"), StandIn(path: "hp", value: Number(6240.0))"#,
        );
        let frame = editor.viewport_frame();
        let screen = frame.screen.expect("a screen");
        assert_eq!((screen.aspect, screen.language), (Aspect::Standard, "ja"));
        assert!(screen.values.contains(&("hp".to_owned(), StandIn::Number(6240.0))));
        refused(&mut editor, r#"StandIn(path: "no_such_path", value: Bool(true))"#);
        let why = refused(&mut editor, r#"StandIn(path: "hp", value: Text("hello"))"#);
        assert!(why.contains("expects a number"), "{why}");
        let values = editor.viewport_frame().screen.expect("a screen").values;
        assert!(values.contains(&("hp".to_owned(), StandIn::Number(6240.0))));
        run(&mut editor, &dir, r#"StandIn(path: "hp", value: Number(33.0))"#);
        refused(&mut editor, r#"Language("xx")"#);
        assert_same(&text_of(&editor), CHARACTER_SCREEN, "previewing edits nothing");
    }

    #[test]
    fn a_hud_path_that_changed_type_takes_no_old_sample_on_open_or_refresh() {
        let dir = TestDir::new("screen_sample");
        let path = dir.write("u/hud.ui.ron", include_str!("../../../content/ui/hud.ui.ron"));
        let revised = HUD_MODEL.replace(r#""fight_words", kind: Number"#, r#""fight_words", kind: Text"#);
        let model = dir.write("u/hud.model.ron", &revised);
        let mut editor = editor(&dir, Some(&path));
        let check = |editor: &mut Editor| {
            let values = editor.viewport_frame().screen.expect("HUD").values;
            assert!(values.contains(&("fight_words".to_owned(), StandIn::Text(String::new()))));
            assert!(
                values.contains(&("banner".to_owned(), StandIn::Text("hud-banner-checkpoint".to_owned())))
            );
        };
        check(&mut editor);
        fs::write(&model, format!("{revised}\n// refresh\n")).expect("outside edit");
        editor.poll(100.0);
        check(&mut editor);
    }

    #[test]
    fn the_screen_pane_follows_the_model_its_document_names() {
        let dir = TestDir::new("screen_model");
        let path = dir.write("u/character.ui.ron", CHARACTER_SCREEN);
        dir.write("u/character.ui.ron.meta", CHARACTER_SCREEN_META);
        dir.write("u/character.model.ron", CHARACTER_MODEL);
        dir.write("u/hud.model.ron", HUD_MODEL);
        let mut editor = editor(&dir, Some(&path));
        let reads = |editor: &mut Editor, path: &str| {
            editor.viewport_frame().screen.expect("a screen").values.iter().any(|(known, _)| known == path)
        };
        run(&mut editor, &dir, r#"StandIn(path: "level", value: Number(77.0))"#);
        assert!(reads(&mut editor, "crit"));
        run(&mut editor, &dir, r#"SetProperty(path: "model", value: "Some(\"hud.model.ron\")")"#);
        assert!(reads(&mut editor, "touch") && !reads(&mut editor, "crit"), "the hud's");
        run(&mut editor, &dir, "Undo");
        assert!(reads(&mut editor, "crit"), "undo names the character's again");
        assert_same(&text_of(&editor), CHARACTER_SCREEN, "the text");
    }

    #[test]
    fn the_screen_pane_reads_its_model_file_again_when_it_changes_on_disk() {
        let dir = TestDir::new("screen_model_disk");
        let path = dir.write("u/character.ui.ron", CHARACTER_SCREEN);
        dir.write("u/character.ui.ron.meta", CHARACTER_SCREEN_META);
        let model = dir.write("u/character.model.ron", CHARACTER_MODEL);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, r#"StandIn(path: "level", value: Number(77.0))"#);
        fs::write(&model, CHARACTER_MODEL.replace("\"crit\"", "\"luck\"")).expect("an outside edit");
        editor.poll(100.0);
        let values = editor.viewport_frame().screen.expect("a screen").values.to_vec();
        assert!(values.iter().any(|(known, _)| known == "luck"), "{values:?}");
        assert!(values.contains(&("level".to_owned(), StandIn::Number(77.0))), "what was typed: {values:?}");
        assert_same(&text_of(&editor), CHARACTER_SCREEN, "following the model edits nothing");
    }

    #[test]
    fn a_days_key_dragged_on_the_look_pane_is_one_step_of_undo() {
        let dir = TestDir::new("look_drag");
        let path = dir.write("l/town_day.ron", LOOKDEV_DAY);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            r#"Begin("move a key of the day"), SetProperty(path: "keys[4].time", value: "13.25"),
            SetProperty(path: "keys[4].time", value: "13.5"), End"#,
        );
        let day = editor.viewport_frame().look.expect("the look-dev stage").look.day.clone();
        assert_eq!(day.keys()[4].time, 13.5, "the stage takes the key where it's dragged");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), LOOKDEV_DAY, "one step of undo");
    }

    /// The kittest's Escape is `Cancel`, after the sequencer key's move.
    #[test]
    fn escape_mid_drag_takes_a_sequencer_key_back() {
        let dir = TestDir::new("seq_escape");
        let path = dir.write("s/square_look.timeline.ron", SQUARE_LOOK);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            r#"Begin("move a key"), MoveKey(key: (lane: Post(Exposure), index: 1), to: 90), Cancel"#,
        );
        assert_same(&text_of(&editor), SQUARE_LOOK, "taken back");
        assert_eq!(editor.current().expect("the timeline").document().history(), (0, 0), "no step");
    }

    /// The kittest's Escape is `Cancel`, after the curve key's move.
    #[test]
    fn escape_mid_drag_takes_an_effect_curves_key_back() {
        let dir = TestDir::new("curve_escape");
        let path = dir.write("fx/default_effects.ron", EFFECTS);
        let mut editor = editor(&dir, Some(&path));
        let alpha = r#"curve: "effects[0].emitters[0].alpha""#;
        run(
            &mut editor,
            &dir,
            &format!(
                r#"Begin("move a curve's key"), MoveCurveKey({alpha}, key: 1, at: 0.5, value: [0.5]), Cancel"#
            ),
        );
        assert_same(&text_of(&editor), EFFECTS, "taken back");
        assert_eq!(editor.current().expect("the effects").document().history(), (0, 0), "no step");
    }

    /// The kittest's Escape is `Cancel`, after the state's key moved.
    #[test]
    fn escape_mid_drag_takes_a_weather_key_back() {
        let dir = TestDir::new("weather_escape");
        let path = dir.write("w/presets.weather.ron", PRESETS);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            r#"Begin("move a key of the day"), SetProperty(path: "states[1].look?.keys[2].time", value: "13.0"), Cancel"#,
        );
        assert_same(&text_of(&editor), PRESETS, "taken back");
        assert_eq!(editor.current().expect("the presets").document().history(), (0, 0), "no step");
    }

    /// The kittest's Escape is `Cancel`, after the dial's turn.
    #[test]
    fn escape_mid_turn_takes_the_key_lights_dial_back() {
        let dir = TestDir::new("dial_escape");
        let path = dir.write("l/town_rigs.ron", LOOKDEV_RIGS);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            r#"Begin("turn a rig's key light"), SetProperty(path: "rigs[0].rig.key.camera_direction.azimuth", value: "-20.0"), Cancel"#,
        );
        assert_same(&text_of(&editor), LOOKDEV_RIGS, "taken back");
        assert_eq!(editor.current().expect("the rigs").document().history(), (0, 0), "no step");
    }

    /// The kittest's lost focus is `End`: what was dragged by then is one step, and nothing after it is.
    #[test]
    fn an_effect_curves_key_is_let_go_when_the_focus_goes() {
        let dir = TestDir::new("curve_focus");
        let path = dir.write("fx/default_effects.ron", EFFECTS);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            &format!(
                r#"Begin("move a curve's key"), MoveCurveKey({SIZE}, key: 1, at: 0.4, value: [0.2]), End"#
            ),
        );
        assert_ne!(text_of(&editor), EFFECTS, "dragged");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), EFFECTS, "one step");
    }

    /// The kittest's lost focus is `End`, as for an effects curve's key.
    #[test]
    fn a_weather_key_is_let_go_when_the_focus_goes() {
        let dir = TestDir::new("weather_focus");
        let path = dir.write("w/presets.weather.ron", PRESETS);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            r#"Begin("move a key"), SetProperty(path: "states[1].look?.keys[2].time", value: "13.0"), End"#,
        );
        assert_ne!(text_of(&editor), PRESETS, "dragged");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), PRESETS, "one step");
    }

    /// A repository's first cook, made after a save found none, is the one the next save remakes, whatever is open:
    /// here a zone, with no moves on the timeline.
    #[test]
    fn a_first_cook_made_after_a_save_is_found_and_remade() {
        let dir = TestDir::new("first_cook");
        let path = dir.write("content/yard.zone.ron", YARD);
        let mut editor = Editor::new(Options {
            file: Some(path.clone()),
            content: None,
            link: Some("127.0.0.1:9".parse().expect("an address")),
            pipeline: Some(path.with_file_name("no_pipeline")),
            game: None,
        });
        run(&mut editor, &dir, r#"SetProperty(path: "grid.cell_size", value: "8.0"), Save"#);
        assert!(editor.cook_stats().is_none(), "there's none yet");
        fs::create_dir_all(dir.0.join("target/content/editor")).expect("a first cook's folder");
        editor.poll(10.0);
        run(&mut editor, &dir, r#"SetProperty(path: "grid.cell_size", value: "16.0"), Save"#);
        assert!(editor.cook_stats().is_some(), "the save asked for a cook");
    }

    /// The kittest's Escape is `Cancel`: the drag's writes are taken back with no step, and nothing is held after.
    #[test]
    fn escape_mid_drag_takes_a_days_key_back() {
        let dir = TestDir::new("look_escape");
        let path = dir.write("l/town_day.ron", LOOKDEV_DAY);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            r#"Begin("move a key of the day"), SetProperty(path: "keys[4].time", value: "13.25"), Cancel"#,
        );
        assert_same(&text_of(&editor), LOOKDEV_DAY, "taken back");
        assert_eq!(editor.current().expect("the day").document().history(), (0, 0), "no step of undo");
        assert!(!editor.current().expect("the day").in_gesture());
    }

    /// The document's side of the kittest of this name: a recorded drag split by a save is two steps. The script
    /// writes the second `Begin` itself, so it proves the history, not that the pane begins again: the kittest
    /// (`panes.rs`) proves that.
    #[test]
    fn a_save_mid_drag_leaves_the_rest_of_the_drag_one_step() {
        let dir = TestDir::new("look_drag_save");
        let path = dir.write("l/town_day.ron", LOOKDEV_DAY);
        let mut editor = editor(&dir, Some(&path));
        // What a recording says: the save ends the drag's gesture under it, so the pane begins another for the rest.
        run(
            &mut editor,
            &dir,
            r#"Begin("move a key of the day"), SetProperty(path: "keys[4].time", value: "14.0"), Save,
            Begin("move a key of the day"), SetProperty(path: "keys[4].time", value: "14.5"),
            SetProperty(path: "keys[4].time", value: "15.0"), SetProperty(path: "keys[4].time", value: "15.5"), End"#,
        );
        let saved = file(&path);
        assert_ne!(saved, LOOKDEV_DAY, "saved an hour on");
        let day = editor.viewport_frame().look.expect("the look-dev stage").look.day.clone();
        assert_eq!(day.keys()[4].time, 15.5, "the stage takes the key where it's dropped");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), &saved, "the rest of the drag is one step");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), LOOKDEV_DAY, "and the drag before the save another");
    }

    /// The skin's daylight stops in `editor`'s current ramp as it reads now.
    fn skin_day(editor: &Editor) -> Vec<sapphire_assets::ramp::ColorStop> {
        let ramp = (sapphire_document::kinds::ramp().parse)(&text_of(editor)).expect("a ramp");
        match &ramp.materials[0].day {
            sapphire_assets::ramp::Ramp::Stops(stops) => stops.stops.clone(),
            sapphire_assets::ramp::Ramp::Image(_) => panic!("the skin's day is stops"),
        }
    }

    /// The document's side of the kittest of this name: the widget writes the whole list of stops, one step (M6
    /// T15b).
    #[test]
    fn a_ramps_stop_added_on_its_row_is_one_step_of_undo() {
        let dir = TestDir::new("ramp_add");
        let path = dir.write("l/character.ramp.ron", CHARACTER_RAMP);
        let mut editor = editor(&dir, Some(&path));
        let command = Command::SetProperty { path: SKIN_DAY.to_owned(), value: SKIN_DAY_ADDED.to_owned() };
        run(&mut editor, &dir, &command.to_text());
        let places: Vec<f32> = skin_day(&editor).iter().map(|stop| stop.at).collect();
        assert_eq!(places, [0.0, 0.35, 0.7, 1.0]);
        assert!(text_of(&editor).contains(SKIN_DAY_ADDED), "spelled as set");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), CHARACTER_RAMP, "one step of undo");
    }

    /// The document's side of the kittest of this name: the picked stop's entry removed, one step (M6 T15b).
    #[test]
    fn a_ramps_stop_removed_is_one_step_of_undo() {
        let dir = TestDir::new("ramp_remove");
        let path = dir.write("l/character.ramp.ron", CHARACTER_RAMP);
        let mut editor = editor(&dir, Some(&path));
        let before = skin_day(&editor);
        run(&mut editor, &dir, &Command::RemoveEntry(format!("{SKIN_DAY}[1]")).to_text());
        assert_eq!(skin_day(&editor), [before[0], before[2]]);
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), CHARACTER_RAMP, "one step of undo");
    }

    /// The document's side of the kittest of this name: a drag is its stop's `at` each frame it moves, in one gesture
    /// (M6 T15b).
    #[test]
    fn a_ramps_stop_dragged_along_its_row_is_one_step_of_undo() {
        let dir = TestDir::new("ramp_drag");
        let path = dir.write("l/character.ramp.ron", CHARACTER_RAMP);
        let mut editor = editor(&dir, Some(&path));
        let at = format!("{SKIN_DAY}[1].at");
        let commands = [
            Command::Begin("move a ramp's stop".to_owned()),
            Command::SetProperty { path: at.clone(), value: "0.65".to_owned() },
            Command::SetProperty { path: at.clone(), value: "0.6".to_owned() },
            Command::SetProperty { path: at, value: "0.55".to_owned() },
            Command::End,
        ];
        let script: Vec<String> = commands.iter().map(Command::to_text).collect();
        run(&mut editor, &dir, &script.join(", "));
        let stops = skin_day(&editor);
        assert_eq!((stops[0].at, stops[1].at, stops[2].at), (0.0, 0.55, 1.0));
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), CHARACTER_RAMP, "one step of undo");
    }

    /// The document's side of the kittest of this name: a stop's colour is its hex, one step (M6 T15b).
    #[test]
    fn a_ramps_stop_recolored_is_one_step_of_undo() {
        let dir = TestDir::new("ramp_recolor");
        let path = dir.write("l/character.ramp.ron", CHARACTER_RAMP);
        let mut editor = editor(&dir, Some(&path));
        let path = format!("{SKIN_DAY}[1].color");
        let command = Command::SetProperty { path, value: "\"#a0b0c0\"".to_owned() };
        run(&mut editor, &dir, &command.to_text());
        assert_eq!(skin_day(&editor)[1].color, "#a0b0c0".parse().expect("a color"));
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), CHARACTER_RAMP, "one step of undo");
    }

    /// The document's side of the kittest of this name: Escape is `Cancel`, and what isn't a colour is refused.
    #[test]
    fn a_colour_typed_as_hex_goes_at_escape_and_into_a_save() {
        let dir = TestDir::new("hex_typed");
        let path = dir.write("l/character.ramp.ron", CHARACTER_RAMP);
        let mut editor = editor(&dir, Some(&path));
        let typed = |hex: &str| {
            let path = format!("{SKIN_DAY}[1].color");
            Command::SetProperty { path, value: format!("\"{hex}\"") }.to_text()
        };
        let set = format!(r#"Begin("recolor"), {}"#, typed("#a0b0c0"));
        run(&mut editor, &dir, &format!("{set}, Cancel"));
        assert_same(&text_of(&editor), CHARACTER_RAMP, "taken back");
        assert!(!editor.is_dirty());
        run(&mut editor, &dir, &format!("{set}, End, Save"));
        let saved = file(&path);
        assert!(saved.contains("#a0b0c0"), "{saved}");
        assert_same(&text_of(&editor), &saved, "saved");
        refused(&mut editor, &typed("#a0b0"));
        assert_same(&text_of(&editor), &saved, "it's no colour");
        assert!(!editor.is_dirty());
    }

    /// In commands the colour is a step before the stop's: the list written has it.
    #[test]
    fn a_stop_added_keeps_the_colour_being_typed() {
        let dir = TestDir::new("hex_then_stop");
        let path = dir.write("l/character.ramp.ron", CHARACTER_RAMP);
        let mut editor = editor(&dir, Some(&path));
        let set =
            |path: String, value: &str| Command::SetProperty { path, value: value.to_owned() }.to_text();
        run(&mut editor, &dir, &set(format!("{SKIN_DAY}[1].color"), "\"#a0b0c0\""));
        let recoloured = text_of(&editor);
        let mut stops = skin_day(&editor);
        stops.insert(2, sapphire_assets::ramp::ColorStop { at: 0.85, ..stops[1] });
        let spelled: Vec<String> = stops
            .iter()
            .map(|stop| format!("(at: {:?}, color: \"{}\", interpolation: None)", stop.at, stop.color))
            .collect();
        run(&mut editor, &dir, &set(SKIN_DAY.to_owned(), &format!("[{}]", spelled.join(", "))));
        assert_eq!(skin_day(&editor), stops);
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), &recoloured, "the stop is a step of its own");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), CHARACTER_RAMP, "and the colour one before it");
    }

    /// The document's side of the kittest of this name: two stops a thousandth apart are each recoloured alone, a
    /// step each (M6 T15b).
    #[test]
    fn near_stops_are_each_picked_and_recolored() {
        let dir = TestDir::new("ramp_near");
        let near = CHARACTER_RAMP.replacen(
            r##"(at: 0.7, color: "#c8c0c0"),"##,
            r##"(at: 0.4, color: "#c8c0c0"), (at: 0.401, color: "#c8c0c0"),"##,
            1,
        );
        assert_ne!(near, CHARACTER_RAMP, "the skin's stop at 0.7 is in the file");
        let path = dir.write("l/character.ramp.ron", &near);
        let mut editor = editor(&dir, Some(&path));
        for (index, hex) in [(1, "#a0b0c0"), (2, "#405060")] {
            let path = format!("{SKIN_DAY}[{index}].color");
            let command = Command::SetProperty { path, value: format!("\"{hex}\"") };
            run(&mut editor, &dir, &command.to_text());
        }
        let stops = skin_day(&editor);
        assert_eq!((stops[1].at, stops[2].at), (0.4, 0.401));
        assert_eq!(stops[1].color, "#a0b0c0".parse().expect("a color"));
        assert_eq!(stops[2].color, "#405060".parse().expect("a color"));
        run(&mut editor, &dir, "Undo");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), &near, "a step each");
    }

    /// The document's side of the kittest of this name: a colour's three channels in one gesture, since a whole array
    /// can't be set (M6 T15b).
    #[test]
    fn a_regions_colour_changed_is_one_step_of_undo() {
        let dir = TestDir::new("region_colour");
        let path = dir.write("l/hero_skin.material.ron", HERO_SKIN);
        let mut editor = editor(&dir, Some(&path));
        let mut commands = vec![Command::Begin("recolor".to_owned())];
        for channel in 0..3 {
            let path = format!("regions[0].shade_color[{channel}]");
            commands.push(Command::SetProperty { path, value: "0.21586053".to_owned() });
        }
        commands.push(Command::End);
        let script: Vec<String> = commands.iter().map(Command::to_text).collect();
        run(&mut editor, &dir, &script.join(", "));
        let material = (sapphire_document::kinds::material().parse)(&text_of(&editor)).expect("a material");
        assert_eq!(material.regions[0].shade_color, [0.215_860_53; 3]);
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), HERO_SKIN, "one step of undo");
    }

    /// An editor looking under `root` alone, as `--run` starts one there.
    fn under(dir: &TestDir, root: &Path) -> Editor {
        let mut editor = editor(dir, None);
        editor.documents_mut().set_roots(vec![root.to_owned()]);
        editor.documents_mut().rescan().expect("a look");
        editor
    }

    #[test]
    fn the_audio_pane_lists_every_shipped_cue_on_its_bus_and_every_bus() {
        let content =
            Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).expect("the workspace").join("content");
        let mut cues = Vec::new();
        let mut mixes = Vec::new();
        let mut folders = vec![content.clone()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(&folder).expect("a folder") {
                let path = entry.expect("an entry").path();
                let name = path.file_name().expect("a name").to_string_lossy().into_owned();
                if name.starts_with('.') {
                    continue;
                } else if path.is_dir() {
                    folders.push(path);
                } else if name.ends_with(".cue.ron") {
                    let cue = Cue::from_document(&file(&path)).expect("a cue");
                    cues.push((path, Some(cue.bus)));
                } else if name.ends_with(".mix.ron") {
                    mixes.push(path);
                }
            }
        }
        cues.sort_by(|a, b| a.0.cmp(&b.0));
        assert!(cues.len() >= 10, "the walk found the cues: {cues:?}");
        assert_eq!(mixes.len(), 1, "one mix: {mixes:?}");
        let mix = Mix::from_document(&file(&mixes[0])).expect("the mix");

        let dir = TestDir::new("shipped_audio");
        let mut editor = under(&dir, &content);
        run(&mut editor, &dir, "OpenPane(Audio)");
        draw(&mut editor);
        let list = editor.audio_list();
        let mut listed: Vec<_> = list.cues().iter().map(|cue| (cue.path.clone(), cue.bus())).collect();
        listed.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(listed, cues);
        let buses: Vec<&str> = list.buses().iter().map(|bus| bus.name.as_str()).collect();
        // Depth first, as the mix's tree has them: a bus's own under it before the next.
        let names: Vec<&str> = mix.buses.iter().map(|bus| bus.name.as_str()).collect();
        let parent = |name: &str| name.rsplit_once('/').map(|(parent, _)| parent.to_owned());
        let mut order = Vec::new();
        let mut pending: Vec<&str> =
            names.iter().rev().filter(|name| parent(name).is_none()).copied().collect();
        while let Some(name) = pending.pop() {
            order.push(name);
            pending.extend(names.iter().rev().filter(|child| parent(child).as_deref() == Some(name)));
        }
        assert_eq!(order.len(), names.len(), "every bus is under a category");
        assert_eq!(buses, order);
        for bus in list.buses() {
            for &at in &bus.cues {
                assert_eq!(list.cues()[at].bus().map(|on| on.mix_name()), Some(bus.name.as_str()));
            }
        }
        let on_buses: usize = list.buses().iter().map(|bus| bus.cues.len()).sum();
        assert_eq!(on_buses, cues.len(), "every cue is on a bus");
    }

    #[test]
    fn a_cue_picked_in_the_audio_pane_opens_its_document_and_the_slot_shows_it() {
        let dir = TestDir::new("audio_pick");
        let heavy = dir.cue("a/hit_heavy.cue.ron", CUE);
        let click = dir.cue("a/click.cue.ron", &CUE.replacen("bus: Sfx", "bus: Ui", 1));
        dir.write("game.mix.ron", MIX);
        dir.write("game.mix.ron.meta", MIX_META);
        let mut editor = under(&dir, &dir.0);
        run(&mut editor, &dir, "OpenPane(Audio)");
        draw(&mut editor);
        assert!(editor.audio_picked().is_none());
        run(&mut editor, &dir, r#"SelectAudio(Cue("a/hit_heavy.cue.ron"))"#);
        assert_eq!(editor.current().expect("opened").path(), heavy);
        assert!(matches!(editor.audio_picked(), Some(Picked::Cue(cue)) if cue.path == heavy));
        run(&mut editor, &dir, r#"SelectAudio(Bus("sfx"))"#);
        assert!(
            matches!(editor.audio_picked(), Some(Picked::Bus(bus)) if bus.name == "sfx" && bus.cues.len() == 1)
        );
        // As a recording kept in a folder beside the cue's names it.
        run(&mut editor, &dir, r#"SelectAudio(Cue("a/../a/hit_heavy.cue.ron"))"#);
        assert!(matches!(editor.audio_picked(), Some(Picked::Cue(cue)) if cue.path == heavy));
        run(&mut editor, &dir, r#"SelectAudio(Bus("sfx"))"#);
        assert!(refused(&mut editor, r#"SelectAudio(Bus("sfx/nowhere"))"#).contains("sfx/nowhere"));
        // A pick the list doesn't hold as a cue is refused, and the bus stays picked.
        dir.write("a/player.moves.ron", PLAYER);
        assert!(refused(&mut editor, r#"SelectAudio(Cue("a/player.moves.ron"))"#).contains("isn't a cue"));
        assert!(refused(&mut editor, r#"SelectAudio(Cue("a/missing.cue.ron"))"#).contains("isn't listed"));
        assert!(matches!(editor.audio_picked(), Some(Picked::Bus(bus)) if bus.name == "sfx"));

        // Someone moves the other cue onto the effects: the list reads it after the set's next look.
        fs::write(&click, CUE).expect("someone's save");
        draw(&mut editor);
        assert!(
            matches!(editor.audio_picked(), Some(Picked::Bus(bus)) if bus.cues.len() == 1),
            "no look yet"
        );
        editor.poll(100.0);
        editor.settle_roots();
        draw(&mut editor);
        assert!(matches!(editor.audio_picked(), Some(Picked::Bus(bus)) if bus.cues.len() == 2));

        // What the kittest's slot asks for, in commands; then another document current lets the bus go for good.
        run(&mut editor, &dir, r#"SelectAudio(Bus("ui"))"#);
        assert!(matches!(editor.audio_picked(), Some(Picked::Bus(bus)) if bus.name == "ui"));
        run(&mut editor, &dir, r#"Open("a/click.cue.ron"), Open("a/hit_heavy.cue.ron")"#);
        assert!(matches!(editor.audio_picked(), Some(Picked::Cue(cue)) if cue.path == heavy));

        run(&mut editor, &dir, r#"SelectAudio(Cue("a/click.cue.ron"))"#);
        assert_eq!(editor.current().expect("opened").path(), click);
        let before = editor.audio_list().cue(&click).expect("listed").revision;
        run(&mut editor, &dir, r#"SetProperty(path: "bus", value: "Music")"#);
        draw(&mut editor);
        let listed = editor.audio_list().cue(&click).expect("listed");
        assert_ne!(listed.revision, before);
        assert!(matches!(editor.audio_picked(), Some(Picked::Cue(cue)) if cue.bus() == Some(Bus::Music)));
        assert!(editor.is_dirty(), "nothing's saved");
    }

    /// A cue whose open is refused (its file gone since the set's last look, so still listed) leaves the bus
    /// picked, as a refused pick does.
    #[test]
    fn a_cue_whose_open_is_refused_keeps_the_bus_pick() {
        let dir = TestDir::new("audio_refused_open");
        let heavy = dir.cue("a/hit_heavy.cue.ron", CUE);
        let gone = dir.cue("a/gone.cue.ron", CUE);
        dir.write("game.mix.ron", MIX);
        dir.write("game.mix.ron.meta", MIX_META);
        let mut editor = under(&dir, &dir.0);
        run(
            &mut editor,
            &dir,
            r#"OpenPane(Audio), SelectAudio(Cue("a/hit_heavy.cue.ron")), SelectAudio(Bus("sfx"))"#,
        );
        fs::remove_file(&gone).expect("someone deletes it");
        assert!(editor.audio_list().cue(&gone).is_some(), "still listed");
        let why = refused(&mut editor, &format!("SelectAudio(Cue({:?}))", gone.display().to_string()));
        assert!(!why.contains("audio pane"), "the open refused it, not the pick: {why}");
        assert_eq!(editor.current().expect("still open").path(), heavy);
        assert!(matches!(editor.audio_picked(), Some(Picked::Bus(bus)) if bus.name == "sfx"));
    }

    /// The graph pane's tests' graph: transitions 0 and 2 both from `ground` to `air`, 3 from `land` to itself.
    const PAIR: &str = include_str!("graphs/pair.animgraph.ron");
    const TRANSITIONS: &str = r#"machines[\"locomotion\"].transitions"#;

    /// An editor on the pair graph, as `--run` starts one on it.
    fn on_pair(dir: &TestDir) -> Editor {
        let path = dir.write("pair.animgraph.ron", PAIR);
        let mut editor = editor(dir, Some(&path));
        assert!(editor.graph_shown().is_some(), "a graph opens in the graph pane");
        draw(&mut editor);
        editor
    }

    /// Runs `pane`, the graph pane's command, then undoes it and runs `properties`, the property pane's commands
    /// for the same edit: each writes the same bytes, and undo gives the graph's back.
    #[track_caller]
    fn same_as_properties(dir: &TestDir, editor: &mut Editor, pane: &str, properties: &str) -> String {
        let before = text_of(editor);
        run(editor, dir, pane);
        let by_pane = text_of(editor);
        assert_ne!(by_pane, before, "{pane} edits");
        run(editor, dir, "Undo");
        assert_same(&text_of(editor), &before, "undo");
        run(editor, dir, properties);
        assert_same(&text_of(editor), &by_pane, pane);
        by_pane
    }

    /// The pair graph's transition whose condition is `when`, from its line's start through its `),` line.
    fn entry<'a>(text: &'a str, when: &str) -> &'a str {
        const START: &str = "                    (\n";
        const END: &str = "                    ),\n";
        let at = text.find(&format!("when: {when:?}")).expect("the transition");
        let start = text[..at].rfind(START).expect("its start");
        let end = at + text[at..].find(END).expect("its end") + END.len();
        &text[start..end]
    }

    #[test]
    fn a_double_click_on_a_layer_opens_its_machine_and_the_breadcrumb_leaves_it() {
        let dir = TestDir::new("graph_scope");
        let mut editor = on_pair(&dir);
        assert_eq!(editor.graph_view().expect("the pane shows the graph").machine(), None, "layers first");
        run(&mut editor, &dir, r#"GraphScope(["locomotion"])"#);
        draw(&mut editor);
        assert_eq!(editor.graph_view().and_then(|view| view.machine()), Some("locomotion"));
        let why = refused(&mut editor, r#"GraphScope(["locomotion", "ground"])"#);
        assert!(why.contains("`ground`"), "{why}");
        run(&mut editor, &dir, "GraphScope([])");
        draw(&mut editor);
        assert_eq!(editor.graph_view().and_then(|view| view.machine()), None);
        assert!(!editor.is_dirty(), "looking in edits nothing");
    }

    #[test]
    fn parallel_transitions_draw_apart_and_each_is_selected_by_its_own_click() {
        let dir = TestDir::new("graph_parallel");
        let mut editor = on_pair(&dir);
        run(&mut editor, &dir, r#"GraphScope(["locomotion"])"#);
        draw(&mut editor);
        let drawn = editor.graph_drawn();
        assert_eq!((drawn.nodes, drawn.wires), (4, 5), "any state, three states, five transitions");
        assert_eq!(text_of(&editor), PAIR, "a selection edits nothing");
    }

    #[test]
    fn a_self_transition_draws_and_is_selected_by_a_click() {
        let dir = TestDir::new("graph_self");
        let mut editor = on_pair(&dir);
        run(&mut editor, &dir, r#"GraphScope(["locomotion"])"#);
        draw(&mut editor);
        assert_eq!(editor.graph_drawn().wires, 5, "the self-transition among them");
        assert_eq!(text_of(&editor), PAIR);
    }

    #[test]
    fn a_selected_parallel_transition_is_held_across_an_edit_that_renumbers_the_list() {
        let dir = TestDir::new("graph_held");
        let mut editor = on_pair(&dir);
        let text = same_as_properties(
            &dir,
            &mut editor,
            r#"GraphDisconnect(machine: "locomotion", transitions: [1])"#,
            &format!(r#"RemoveEntry("{TRANSITIONS}[1]")"#),
        );
        assert_same(&text, &PAIR.replacen(entry(PAIR, "grounded"), "", 1), "a hand edit");
    }

    #[test]
    fn a_disconnect_button_removes_the_selected_transition_as_one_step() {
        let dir = TestDir::new("graph_disconnect");
        let mut editor = on_pair(&dir);
        same_as_properties(
            &dir,
            &mut editor,
            r#"GraphDisconnect(machine: "locomotion", transitions: [3, 0])"#,
            &format!(
                r#"Begin("disconnect"), RemoveEntry("{TRANSITIONS}[3]"), RemoveEntry("{TRANSITIONS}[0]"), End"#
            ),
        );
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), PAIR, "one step");
        let why = refused(&mut editor, r#"GraphDisconnect(machine: "locomotion", transitions: [5])"#);
        assert!(why.contains("no transition 5"), "{why}");
    }

    /// The kittest's pull lands as the disconnect of the transition selected into air's input, the first of the
    /// two from ground, not the last in.
    #[test]
    fn a_wire_pulled_off_a_states_input_is_the_selected_one() {
        let dir = TestDir::new("graph_pull_selected");
        let mut editor = on_pair(&dir);
        same_as_properties(
            &dir,
            &mut editor,
            r#"GraphDisconnect(machine: "locomotion", transitions: [0])"#,
            &format!(r#"RemoveEntry("{TRANSITIONS}[0]")"#),
        );
        assert_same(
            &text_of(&editor),
            &PAIR.replacen(entry(PAIR, "!grounded"), "", 1),
            "the first from ground",
        );
    }

    #[test]
    fn a_node_dragged_in_the_graph_pane_writes_its_place_as_one_step() {
        let dir = TestDir::new("graph_move");
        let mut editor = on_pair(&dir);
        run(&mut editor, &dir, r#"GraphMove([("machines[\"locomotion\"].states[\"air\"]", (300.0, 40.5))])"#);
        let layout = editor.graph_layout_shown().expect("a layout made beside the graph");
        assert_eq!(editor.current().expect("current").id(), layout, "the layout is the step's document");
        let moved = text_of(&editor);
        run(&mut editor, &dir, "Undo");
        let empty = text_of(&editor);
        assert!(!empty.contains("node:"), "{empty}");
        run(
            &mut editor,
            &dir,
            r#"Begin("move"), AddEntry("nodes"),
               SetProperty(path: "nodes[0].node", value: "\"machines[\\\"locomotion\\\"].states[\\\"air\\\"]\""),
               SetProperty(path: "nodes[0].at[0]", value: "300.0"), SetProperty(path: "nodes[0].at[1]", value: "40.5"),
               End"#,
        );
        assert_same(&text_of(&editor), &moved, "the move");
        // A place the layout has already moves in place.
        run(&mut editor, &dir, r#"GraphMove([("machines[\"locomotion\"].states[\"air\"]", (-20.0, 40.5))])"#);
        let again = text_of(&editor);
        assert_eq!(again.matches("node:").count(), 1, "{again}");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), &moved, "undo gives the place back");
        run(&mut editor, &dir, r#"SetProperty(path: "nodes[0].at[0]", value: "-20.0")"#);
        assert_same(&text_of(&editor), &again, "a move again");
        // Saved, the layout sits beside its graph.
        run(&mut editor, &dir, "SaveAll");
        let beside = dir.0.join("pair.animgraph.layout.ron");
        assert_same(&file(&beside), &again, "the sidecar on disk");
        assert_same(&file(&dir.0.join("pair.animgraph.ron")), PAIR, "the graph");
    }

    #[test]
    fn a_connection_writes_what_the_property_commands_write() {
        let dir = TestDir::new("graph_connect");
        let mut editor = on_pair(&dir);
        same_as_properties(
            &dir,
            &mut editor,
            r#"GraphConnect(machine: "locomotion", from: "*", to: "air")"#,
            &format!(
                r#"Begin("connect"), AddEntry("{TRANSITIONS}"),
                   SetProperty(path: "{TRANSITIONS}[5].from", value: "\"*\""),
                   SetProperty(path: "{TRANSITIONS}[5].to", value: "\"air\""),
                   SetProperty(path: "{TRANSITIONS}[5].when", value: "\"false\""), End"#
            ),
        );
        let why = refused(&mut editor, r#"GraphConnect(machine: "locomotion", from: "ground", to: "*")"#);
        assert!(why.contains("no state `*`"), "{why}");
    }

    /// A graph command inside a gesture already under way is part of its step, as the property pane's edits are
    /// (M6 T17b's line review): a connect and its condition written, between `Begin` and `End`, are one step of
    /// undo, and so are a reorder and an edit of the transition it moved.
    #[test]
    fn a_graph_command_inside_a_gesture_is_part_of_its_step() {
        let dir = TestDir::new("graph_gesture");
        let mut editor = on_pair(&dir);
        run(
            &mut editor,
            &dir,
            &format!(
                r#"Begin("connect"), GraphConnect(machine: "locomotion", from: "land", to: "ground"),
                   SetProperty(path: "{TRANSITIONS}[5].when", value: "\"grounded\""), End"#
            ),
        );
        let connected = text_of(&editor);
        let written = r#"(from: "land", to: "ground", when: "grounded", decay: 0)"#;
        assert!(connected.contains(written), "{connected}");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), PAIR, "the connect and its condition, one step");
        run(&mut editor, &dir, "Redo");
        assert_same(&text_of(&editor), &connected, "redone whole");
        run(&mut editor, &dir, "Undo");
        run(
            &mut editor,
            &dir,
            &format!(
                r#"Begin("reorder"), GraphReorder(machine: "locomotion", transition: 2, by: -1),
                   SetProperty(path: "{TRANSITIONS}[0].when", value: "\"smoothed_speed > 8.0\""), End"#
            ),
        );
        assert!(text_of(&editor).contains("smoothed_speed > 8.0"), "{}", text_of(&editor));
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), PAIR, "the reorder and its edit, one step");
    }

    /// A reorder moves a transition one place: any `by` but -1 or 1 is refused, saying so, and edits nothing
    /// (M6 T17b's line review: a swap two places apart would move the one passed as well).
    #[test]
    fn a_reorder_by_more_than_one_place_is_refused() {
        let dir = TestDir::new("graph_reorder_far");
        // Ground's three transitions, so a move of two places has somewhere to go.
        let path = dir.write(
            "pair.animgraph.ron",
            &PAIR.replacen(
                "from: \"land\",\n                        to: \"land\"",
                "from: \"ground\",\n                        to: \"land\"",
                1,
            ),
        );
        let mut editor = editor(&dir, Some(&path));
        let before = text_of(&editor);
        for by in [2, -2, 0] {
            let why = refused(
                &mut editor,
                &format!(r#"GraphReorder(machine: "locomotion", transition: 0, by: {by})"#),
            );
            assert!(why.contains("by -1 or 1"), "{by}: {why}");
        }
        assert_same(&text_of(&editor), &before, "nothing moved");
        assert!(!editor.is_dirty());
    }

    #[test]
    fn a_rewire_writes_what_a_set_property_writes() {
        let dir = TestDir::new("graph_rewire");
        let mut editor = on_pair(&dir);
        same_as_properties(
            &dir,
            &mut editor,
            r#"GraphRewire(machine: "locomotion", transition: 2, to: "land")"#,
            &format!(r#"SetProperty(path: "{TRANSITIONS}[2].to", value: "\"land\"")"#),
        );
    }

    #[test]
    fn a_reorder_writes_what_moving_the_entry_by_hand_writes() {
        let dir = TestDir::new("graph_reorder");
        let mut editor = on_pair(&dir);
        run(&mut editor, &dir, r#"GraphReorder(machine: "locomotion", transition: 2, by: -1)"#);
        // Swapped: air's transition between them keeps its place.
        let (first, second) = (entry(PAIR, "!grounded"), entry(PAIR, "smoothed_speed > 9.0"));
        let by_hand =
            PAIR.replacen(first, "\u{0}", 1).replacen(second, first, 1).replacen("\u{0}", second, 1);
        assert_same(&text_of(&editor), &by_hand, "earlier among ground's");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), PAIR, "undo");
        // Air has one transition: it has nowhere to go.
        let why = refused(&mut editor, r#"GraphReorder(machine: "locomotion", transition: 1, by: 1)"#);
        assert!(why.contains("can't move"), "{why}");
    }

    #[test]
    fn a_reorder_keeps_an_any_state_transition_between_the_two_where_it_was() {
        let dir = TestDir::new("graph_reorder_any");
        // Air's transition, between ground's two, comes from any state: the player tries it between them.
        let any = PAIR.replacen(
            "from: \"air\",\n                        to: \"land\"",
            "from: \"*\",\n                        to: \"land\"",
            1,
        );
        assert_ne!(any, PAIR);
        let path = dir.write("pair.animgraph.ron", &any);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, r#"GraphReorder(machine: "locomotion", transition: 0, by: 1)"#);
        let (first, second, between) =
            (entry(&any, "!grounded"), entry(&any, "smoothed_speed > 9.0"), entry(&any, "grounded"));
        let text = text_of(&editor);
        let at = |entry: &str| text.find(entry).expect("an entry");
        assert!(
            at(second) < at(between) && at(between) < at(first),
            "ground's second, then any state's, then its first"
        );
        let by_hand = any.replacen(first, "\u{0}", 1).replacen(second, first, 1).replacen("\u{0}", second, 1);
        assert_same(&text, &by_hand, "a swap");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), &any, "one step");
    }

    #[test]
    fn a_selected_parallel_transition_moved_later_stays_selected() {
        let dir = TestDir::new("graph_later");
        let mut editor = on_pair(&dir);
        run(&mut editor, &dir, r#"GraphReorder(machine: "locomotion", transition: 0, by: 1)"#);
        run(&mut editor, &dir, r#"GraphReorder(machine: "locomotion", transition: 2, by: -1)"#);
        assert_same(&text_of(&editor), PAIR, "back where it was");
        run(&mut editor, &dir, r#"GraphDisconnect(machine: "locomotion", transitions: [0])"#);
        assert_same(&text_of(&editor), &PAIR.replacen(entry(PAIR, "!grounded"), "", 1), "disconnected");
    }

    /// The selection the next draw reads: a script's test selects as a click would, through a test-only entry.
    fn selected(editor: &mut Editor) -> Vec<u64> {
        draw(editor);
        editor.graph_canvas().selected_wires().map(|key| key.0).collect()
    }

    fn select(editor: &mut Editor, places: &[u64]) {
        // The view of the machine a scope just opened is built by a draw.
        draw(editor);
        editor.select_graph_wires_for_tests(places);
        assert_eq!(selected(editor), places, "selected");
    }

    #[test]
    fn a_disconnect_naming_a_place_twice_keeps_the_rest_selected() {
        let dir = TestDir::new("graph_disconnect_twice");
        let mut editor = on_pair(&dir);
        run(&mut editor, &dir, r#"GraphScope(["locomotion"])"#);
        select(&mut editor, &[1]);
        run(&mut editor, &dir, r#"GraphDisconnect(machine: "locomotion", transitions: [0, 0])"#);
        assert_same(&text_of(&editor), &PAIR.replacen(entry(PAIR, "!grounded"), "", 1), "one removed");
        assert_eq!(selected(&mut editor), [0]);
    }

    #[test]
    fn a_disconnect_before_a_selected_parallel_wire_keeps_it_selected() {
        let dir = TestDir::new("graph_disconnect_before");
        let mut editor = on_pair(&dir);
        run(&mut editor, &dir, r#"GraphScope(["locomotion"])"#);
        select(&mut editor, &[2]);
        run(&mut editor, &dir, r#"GraphDisconnect(machine: "locomotion", transitions: [0])"#);
        assert_eq!(selected(&mut editor), [1]);
    }

    #[test]
    fn a_rewire_undone_and_redone_keeps_its_selection() {
        let dir = TestDir::new("graph_rewire_undo");
        let mut editor = on_pair(&dir);
        run(&mut editor, &dir, r#"GraphScope(["locomotion"])"#);
        select(&mut editor, &[0]);
        run(&mut editor, &dir, r#"GraphRewire(machine: "locomotion", transition: 0, to: "land")"#);
        assert_eq!(selected(&mut editor), [0]);
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), PAIR, "undone");
        assert_eq!(selected(&mut editor), [0], "undone");
        run(&mut editor, &dir, "Redo");
        assert_eq!(selected(&mut editor), [0], "redone");
    }

    #[test]
    fn a_property_edit_of_a_selected_transitions_condition_keeps_it() {
        let dir = TestDir::new("graph_when_edit");
        let mut editor = on_pair(&dir);
        run(&mut editor, &dir, r#"GraphScope(["locomotion"])"#);
        select(&mut editor, &[0]);
        run(
            &mut editor,
            &dir,
            r#"SetProperty(path: "machines[\"locomotion\"].transitions[0].when", value: "\"!grounded && true\"")"#,
        );
        assert!(text_of(&editor).contains("!grounded && true"));
        assert_eq!(selected(&mut editor), [0]);
    }

    #[test]
    fn a_reorder_of_siblings_equal_but_for_decay_keeps_the_one_selected() {
        let dir = TestDir::new("graph_decay_siblings");
        let mut editor = on_text(&dir, &decay_siblings());
        run(&mut editor, &dir, r#"GraphScope(["locomotion"])"#);
        select(&mut editor, &[0]);
        run(&mut editor, &dir, r#"GraphReorder(machine: "locomotion", transition: 0, by: 1)"#);
        assert_eq!(selected(&mut editor), [2], "the one with decay 6, moved");
    }

    /// The pair graph with its third transition made the first's but for its decay.
    fn decay_siblings() -> String {
        let third = "when: \"smoothed_speed > 9.0\",\n                        decay: 6,";
        assert_eq!(PAIR.matches(third).count(), 1, "the third transition's spelling");
        PAIR.replace(third, "when: \"!grounded\",\n                        decay: 3,")
    }

    /// The pair graph with its `air` playing a machine of its own, `upper`, whose first transition is the same as
    /// `locomotion`'s second and whose second is `land` back to itself.
    fn nested() -> String {
        let air = "plays: Clip(\n                            clip: \"fall\",\n                            looping: true,\n                        ),";
        assert_eq!(PAIR.matches(air).count(), 1);
        let end = "        ],\n        layers: [";
        assert_eq!(PAIR.matches(end).count(), 1);
        let upper = r#"            (
                name: "upper",
                start: "air",
                states: [
                    (name: "air", plays: Clip(clip: "fall", looping: true)),
                    (name: "land", plays: Clip(clip: "idle")),
                ],
                transitions: [
                    (from: "air", to: "land", when: "grounded", decay: 4),
                    (from: "land", to: "land", when: "false", decay: 2),
                ],
            ),
"#;
        PAIR.replace(air, "plays: Machine(\"upper\"),").replace(end, &format!("{upper}{end}"))
    }

    /// The pair graph with its fourth transition made its third's twin, the same in everything.
    fn twins() -> String {
        let fourth = "from: \"land\",\n                        to: \"land\",\n                        when: \"false\",\n                        decay: 2,";
        assert_eq!(PAIR.matches(fourth).count(), 1);
        PAIR.replace(
            fourth,
            "from: \"ground\",\n                        to: \"air\",\n                        when: \"smoothed_speed > 9.0\",\n                        decay: 6,",
        )
    }

    /// An editor on the graph `text`, its graph pane drawn once.
    fn on_text(dir: &TestDir, text: &str) -> Editor {
        let path = dir.write("pair.animgraph.ron", text);
        let mut editor = editor(dir, Some(&path));
        draw(&mut editor);
        editor
    }

    #[test]
    fn a_rename_that_trims_the_scope_clears_the_selection() {
        let dir = TestDir::new("graph_trim_clears");
        let mut editor = on_text(&dir, &nested());
        run(&mut editor, &dir, r#"GraphScope(["locomotion", "upper"])"#);
        select(&mut editor, &[0]);
        run(&mut editor, &dir, r#"SetProperty(path: "machines[\"upper\"].name", value: "\"upper2\"")"#);
        assert_eq!(selected(&mut editor), [] as [u64; 0], "not `locomotion`'s twin of it");
        assert_eq!(editor.graph_view().and_then(|view| view.machine()), Some("locomotion"), "trimmed");
    }

    #[test]
    fn an_edit_of_another_machine_keeps_the_selection_shown() {
        let dir = TestDir::new("graph_other_machine");
        let mut editor = on_text(&dir, &nested());
        run(&mut editor, &dir, r#"GraphScope(["locomotion"])"#);
        select(&mut editor, &[2]);
        run(&mut editor, &dir, r#"GraphRewire(machine: "upper", transition: 1, to: "air")"#);
        assert!(text_of(&editor).contains(r#"from: "land", to: "air""#), "upper's rewired");
        assert_eq!(selected(&mut editor), [2]);
    }

    #[test]
    fn a_twin_made_ahead_of_a_selected_transition_leaves_it_selected() {
        let dir = TestDir::new("graph_twin_ahead");
        let mut editor = on_pair(&dir);
        run(&mut editor, &dir, r#"GraphScope(["locomotion"])"#);
        select(&mut editor, &[2]);
        run(
            &mut editor,
            &dir,
            r#"SetProperty(path: "machines[\"locomotion\"].transitions[0].when", value: "\"smoothed_speed > 9.0\"")"#,
        );
        assert_eq!(selected(&mut editor), [2], "not the one just edited");
    }

    #[test]
    fn a_selected_transition_made_a_twin_keeps_its_selection_through_undo_and_redo() {
        let dir = TestDir::new("graph_made_twin");
        let mut editor = on_pair(&dir);
        run(&mut editor, &dir, r#"GraphScope(["locomotion"])"#);
        select(&mut editor, &[0]);
        run(
            &mut editor,
            &dir,
            r#"SetProperty(path: "machines[\"locomotion\"].transitions[0].when", value: "\"smoothed_speed > 9.0\"")"#,
        );
        assert_eq!(selected(&mut editor), [0], "made a twin of 2");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), PAIR, "undone");
        assert_eq!(selected(&mut editor), [0], "undone");
        run(&mut editor, &dir, "Redo");
        assert_eq!(selected(&mut editor), [0], "redone");
    }

    #[test]
    fn an_edit_straight_after_a_reorder_keeps_the_one_moved() {
        let dir = TestDir::new("graph_reorder_then_edit");
        let mut editor = on_pair(&dir);
        run(&mut editor, &dir, r#"GraphScope(["locomotion"])"#);
        select(&mut editor, &[0]);
        // One script, so no draw comes between the two.
        run(
            &mut editor,
            &dir,
            r#"GraphReorder(machine: "locomotion", transition: 0, by: 1),
            SetProperty(path: "machines[\"locomotion\"].transitions[2].when", value: "\"!grounded && true\"")"#,
        );
        assert_eq!(selected(&mut editor), [2], "the one moved and edited");
    }

    #[test]
    fn a_disconnect_before_a_selected_twin_keeps_it_selected() {
        let dir = TestDir::new("graph_disconnect_twin");
        let mut editor = on_text(&dir, &twins());
        run(&mut editor, &dir, r#"GraphScope(["locomotion"])"#);
        select(&mut editor, &[3]);
        run(&mut editor, &dir, r#"GraphDisconnect(machine: "locomotion", transitions: [2])"#);
        assert_eq!(selected(&mut editor), [2], "the twin left, one place earlier");
    }

    /// A machine and a state named with a combining mark and a control character are edited where they are and
    /// written as they are: a rewire onto the state writes the property pane's bytes, its path built from steps.
    #[test]
    fn names_with_a_combining_mark_and_a_control_character_are_edited_as_named() {
        let dir = TestDir::new("graph_marked_names");
        let (machine, state) = ("lo\u{301}co\u{7}", "la\u{301}nd\u{7}");
        let quoted = |name: &str| ron::to_string(name).expect("a name");
        let text = PAIR.replace("\"locomotion\"", &quoted(machine)).replace("\"land\"", &quoted(state));
        let path = dir.write("pair.animgraph.ron", &text);
        let mut editor = editor(&dir, Some(&path));
        draw(&mut editor);
        let field = sapphire_editor::graph_pane::transitions_path(machine)
            .join(sapphire_document::Step::Index(0))
            .join(sapphire_document::Step::Field("to".to_owned()));
        let by_pane = same_as_properties(
            &dir,
            &mut editor,
            &format!("GraphRewire(machine: {}, transition: 0, to: {})", quoted(machine), quoted(state)),
            &format!("SetProperty(path: {}, value: {})", quoted(&field.to_string()), quoted(&quoted(state))),
        );
        let graph = sapphire_assets::graph::v2::AnimGraph::from_document(&by_pane).expect("it reads");
        let shown = graph.machines.iter().find(|each| each.name == machine).expect("the machine, as named");
        assert_eq!(shown.transitions[0].to, state, "the state, as named");
    }

    #[test]
    fn a_machine_first_shows_round_its_start_at_a_zoom_its_titles_draw_at() {
        let dir = TestDir::new("graph_first_fit");
        let mut editor = on_pair(&dir);
        run(&mut editor, &dir, r#"GraphScope(["locomotion"])"#);
        draw(&mut editor);
        assert!(editor.graph_canvas().view().zoom >= 0.55, "zoom {}", editor.graph_canvas().view().zoom);
    }

    #[test]
    fn a_selected_transition_moved_later_undone_and_redone_stays_selected() {
        let dir = TestDir::new("graph_later_undo");
        let mut editor = on_pair(&dir);
        run(&mut editor, &dir, r#"GraphScope(["locomotion"])"#);
        select(&mut editor, &[0]);
        run(&mut editor, &dir, r#"GraphReorder(machine: "locomotion", transition: 0, by: 1)"#);
        let later = text_of(&editor);
        assert_eq!(selected(&mut editor), [2], "the moved transition");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), PAIR, "undone");
        assert_eq!(selected(&mut editor), [0], "undone");
        run(&mut editor, &dir, "Redo");
        assert_same(&text_of(&editor), &later, "redone");
        assert_eq!(selected(&mut editor), [2], "redone");
    }

    #[test]
    fn a_rewire_keeps_the_selection_as_it_was() {
        let dir = TestDir::new("graph_rewire_selection");
        let mut editor = on_pair(&dir);
        run(&mut editor, &dir, r#"GraphScope(["locomotion"])"#);
        select(&mut editor, &[0, 1]);
        run(&mut editor, &dir, r#"GraphRewire(machine: "locomotion", transition: 0, to: "land")"#);
        assert_ne!(text_of(&editor), PAIR, "rewired");
        let mut both = selected(&mut editor);
        both.sort_unstable();
        assert_eq!(both, [0, 1], "the rewired one, selected, beside the other");
        select(&mut editor, &[1]);
        run(&mut editor, &dir, r#"GraphRewire(machine: "locomotion", transition: 0, to: "air")"#);
        assert_same(&text_of(&editor), PAIR, "rewired back");
        assert_eq!(selected(&mut editor), [1], "the rewired one wasn't selected");
    }

    #[test]
    fn a_disconnect_keeps_the_rest_of_the_selection() {
        let dir = TestDir::new("graph_disconnect_selection");
        let mut editor = on_pair(&dir);
        run(&mut editor, &dir, r#"GraphScope(["locomotion"])"#);
        select(&mut editor, &[1, 3]);
        run(&mut editor, &dir, r#"GraphDisconnect(machine: "locomotion", transitions: [1])"#);
        assert_same(&text_of(&editor), &PAIR.replacen(entry(PAIR, "grounded"), "", 1), "disconnected");
        assert_eq!(selected(&mut editor), [2], "the self-transition, one place earlier");
    }

    #[test]
    fn opening_a_graph_leaves_the_viewport_showing() {
        let dir = TestDir::new("graph_beside_viewport");
        let mut editor = on_pair(&dir);
        run(&mut editor, &dir, r#"OpenPane(Viewport), GraphScope(["locomotion"])"#);
        draw(&mut editor);
        assert!(editor.viewport().drawn_this_pass(), "beside the graph pane, not behind it");
    }

    /// Save saves the current document alone: after a connect and a move, the layout, with the graph's edit left
    /// for its own Save.
    #[test]
    fn a_save_after_a_move_saves_the_layout_and_leaves_the_graphs_edit() {
        let dir = TestDir::new("graph_save");
        let mut editor = on_pair(&dir);
        let node = r#"("machines[\"locomotion\"].states[\"air\"]", (300.0, 40.5))"#;
        run(
            &mut editor,
            &dir,
            &format!(
                r#"GraphConnect(machine: "locomotion", from: "air", to: "ground"), GraphMove([{node}]), Save"#
            ),
        );
        let layout = file(&dir.0.join("pair.animgraph.layout.ron"));
        assert!(layout.contains("node:"), "{layout}");
        assert_same(&file(&dir.0.join("pair.animgraph.ron")), PAIR, "the graph, unsaved");
        // Undo takes the current document's step, the move, though the connect came first.
        run(&mut editor, &dir, "Undo");
        assert!(!text_of(&editor).contains("node:"), "{}", text_of(&editor));
    }

    #[test]
    fn a_refused_move_makes_no_layout_or_history() {
        let dir = TestDir::new("graph_refused_move");
        let mut editor = on_pair(&dir);
        let path = dir.0.join("pair.animgraph.layout.ron");
        let sidecar = sapphire_document::identity::sidecar_path(&path);
        let node = r#"("machines[\"locomotion\"].states[\"air\"]", (300.0, 40.5))"#;
        for (command, reason) in [
            ("GraphMove([])".to_owned(), "at least one node"),
            (r#"GraphMove([("air", (NaN, 40.5))])"#.to_owned(), "must be numbers"),
            (format!(r#"GraphMove([{node}, ("ground", (42.0, inf))])"#), "must be numbers"),
        ] {
            let why = refused(&mut editor, &command);
            assert!(why.contains(reason), "{why}");
            assert!(editor.graph_layout_shown().is_none());
            assert!(!path.exists() && !sidecar.exists());
            assert_same(&text_of(&editor), PAIR, "unchanged graph");
            assert_eq!(editor.current().expect("graph").document().history(), (0, 0));
        }
        run(&mut editor, &dir, &format!("GraphMove([{node}])"));
        assert!(path.exists() && sidecar.exists());
        assert!(editor.graph_layout_shown().is_some());
        assert_eq!(editor.current().expect("layout").document().history().1, 1);
    }

    /// A layout opens with its graph and can't be opened alone, so a recording couldn't say a refusal went to one: it
    /// stays on the document it was on.
    #[test]
    fn a_refused_field_of_a_layout_stays_on_the_current_document() {
        let dir = TestDir::new("graph_layout_field");
        let mut editor = on_pair(&dir);
        let node = r#"("machines[\"locomotion\"].states[\"air\"]", (300.0, 40.5))"#;
        run(&mut editor, &dir, &format!(r#"GraphMove([{node}]), Open("pair.animgraph.ron")"#));
        editor.record_to(dir.0.join(format!("session{SCRIPT_SUFFIX}")));
        let kept = editor.recorded().expect("recording").commands.len();
        let document = dir.0.join("pair.animgraph.layout.ron");
        let gone = Field { document, path: "no_such_field".to_owned() };
        editor.run(Command::SelectField(gone)).expect_err("no such field");
        assert_eq!(editor.current().expect("a document").file_name(), "pair.animgraph.ron");
        assert_eq!(editor.recorded().expect("recording").commands.len(), kept);
    }

    #[test]
    fn a_closed_layout_is_opened_again_for_the_next_move() {
        let dir = TestDir::new("graph_closed_layout");
        let mut editor = on_pair(&dir);
        let node = r#"("machines[\"locomotion\"].states[\"air\"]", (300.0, 40.5))"#;
        run(&mut editor, &dir, &format!("GraphMove([{node}]), Save, Close"));
        draw(&mut editor);
        let elsewhere = r#"("machines[\"locomotion\"].states[\"air\"]", (420.0, 96.5))"#;
        run(&mut editor, &dir, &format!("GraphMove([{elsewhere}])"));
        let layout = editor.graph_layout_shown().expect("the layout, open again");
        assert_eq!(editor.current().expect("current").id(), layout);
        assert_eq!(text_of(&editor).matches("node:").count(), 1, "{}", text_of(&editor));
        assert!(
            text_of(&editor).contains("420.0") && !text_of(&editor).contains("300.0"),
            "{}",
            text_of(&editor)
        );
    }

    /// A move a script runs straight after the layout is closed, with no draw between, edits the layout opened
    /// again, not the one closed.
    #[test]
    fn a_layout_closed_and_moved_with_no_draw_between_is_opened_again() {
        let dir = TestDir::new("graph_closed_no_draw");
        let mut editor = on_pair(&dir);
        let node = r#"("machines[\"locomotion\"].states[\"air\"]", (300.0, 40.5))"#;
        let elsewhere = r#"("machines[\"locomotion\"].states[\"air\"]", (420.0, 96.5))"#;
        run(&mut editor, &dir, &format!("GraphMove([{node}]), Save, Close, GraphMove([{elsewhere}])"));
        let layout = editor.graph_layout_shown().expect("the layout, open again");
        assert_eq!(editor.current().expect("current").id(), layout);
        assert!(text_of(&editor).contains("420.0"), "{}", text_of(&editor));
        run(&mut editor, &dir, "Save, Close, GraphDropStale");
        let layout = editor.graph_layout_shown().expect("dropping stale places opens it again too");
        assert_eq!(editor.current().expect("current").id(), layout, "and goes to it, a live document");
        assert!(editor.current().expect("current").path().ends_with("pair.animgraph.layout.ron"));
    }

    /// The first effect's first emitter's size curve, as the effects pane's commands name it (M6 T14).
    const SIZE: &str = r#"curve: "effects[0].emitters[0].size""#;

    #[test]
    fn an_effect_curves_key_dragged_is_one_step_of_undo() {
        let dir = TestDir::new("curve_drag");
        let path = dir.write("fx/default_effects.ron", EFFECTS);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            &format!(
                r#"Begin("move a curve's key"), MoveCurveKey({SIZE}, key: 1, at: 0.35, value: [0.18]),
                MoveCurveKey({SIZE}, key: 1, at: 0.5, value: [0.12]), End"#
            ),
        );
        assert_same(
            &text_of(&editor),
            &EFFECTS.replacen(
                "size: [(0.0, 0.16), (0.3, 0.3), (1.0, 0.04)]",
                "size: [(0.0, 0.16), (0.5, 0.12), (1.0, 0.04)]",
                1,
            ),
            "the key moved",
        );
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), EFFECTS, "one step");
        // Past its neighbour, it's refused, and the bytes stay.
        let why = refused(&mut editor, &format!("MoveCurveKey({SIZE}, key: 1, at: 1.5, value: [0.12])"));
        assert!(why.contains("0 to 1") || why.contains("past"), "{why}");
        let why = refused(&mut editor, &format!("MoveCurveKey({SIZE}, key: 0, at: 0.35, value: [0.16])"));
        assert!(why.contains("past"), "{why}");
        assert_same(&text_of(&editor), EFFECTS, "refused");
    }

    /// The twin of the first key's drag, by the rule that every kittest has one: the script the drag records, the key
    /// at its own time, 0, with only the value moved. `MoveCurveKey` writes the time it's given and never goes through
    /// `Keys::dragged_time`, so this holds the step and its undo, not the pin; the unit test and the kittest hold that.
    #[test]
    fn an_effect_curves_first_key_dragged_keeps_its_time() {
        let dir = TestDir::new("curve_first");
        let path = dir.write("fx/default_effects.ron", EFFECTS);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            &format!(
                r#"Begin("move a curve's key"), MoveCurveKey({SIZE}, key: 0, at: 0.0, value: [0.1]), End"#
            ),
        );
        assert_same(
            &text_of(&editor),
            &EFFECTS.replacen(
                "size: [(0.0, 0.16), (0.3, 0.3), (1.0, 0.04)]",
                "size: [(0.0, 0.1), (0.3, 0.3), (1.0, 0.04)]",
                1,
            ),
            "only the value moved",
        );
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), EFFECTS, "one step");
    }

    #[test]
    fn an_effect_curves_keys_are_added_removed_and_refused() {
        let dir = TestDir::new("curve_keys");
        let path = dir.write("fx/default_effects.ron", EFFECTS);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, &format!("AddCurveKey({SIZE}, at: 0.65)"));
        let added = text_of(&editor);
        assert_ne!(added, EFFECTS);
        assert!(added.contains("size: [(0.0, 0.16), (0.3, 0.3), (0.65, 0.1"), "halfway, on the curve");
        run(&mut editor, &dir, &format!("RemoveCurveKey({SIZE}, key: 2)"));
        assert_same(&text_of(&editor), EFFECTS, "taken out to the bytes");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), &added, "the removal is a step");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), EFFECTS, "and the addition");

        let five: Vec<String> = ["0.6", "0.8", "0.9", "0.95", "0.975"]
            .iter()
            .map(|at| format!("AddCurveKey({SIZE}, at: {at})"))
            .collect();
        run(&mut editor, &dir, &five.join(", "));
        let full = text_of(&editor);
        let why = refused(&mut editor, &format!("AddCurveKey({SIZE}, at: 0.99)"));
        assert!(why.contains("at most 8"), "{why}");
        assert_same(&text_of(&editor), &full, "a ninth key is refused");
        run(&mut editor, &dir, "Undo, Undo, Undo, Undo, Undo");
        assert_same(&text_of(&editor), EFFECTS, "five steps back");

        // A curve keeps its last key.
        let rays = r#"curve: "effects[0].emitters[3].alpha""#;
        run(&mut editor, &dir, &format!("RemoveCurveKey({rays}, key: 2), RemoveCurveKey({rays}, key: 1)"));
        let why = refused(&mut editor, &format!("RemoveCurveKey({rays}, key: 0)"));
        assert!(why.contains("at least one"), "{why}");
        run(&mut editor, &dir, "Undo, Undo");
        assert_same(&text_of(&editor), EFFECTS, "the last key stays");

        // A layer that only bends has no colour: no key is shaped by it, and nothing panics.
        let bend = r#"curve: "effects[17].meshes[0].color""#;
        let why = refused(&mut editor, &format!("AddCurveKey({bend}, at: 0.5)"));
        assert!(why.contains("no keys"), "{why}");
        assert_same(&text_of(&editor), EFFECTS, "refused");
    }

    /// What the effects pane's drag of the flash's alpha key past its widget and back sends, held to 0 to 1: only
    /// the move back, which reads, one step of undo (M6 T14's line review).
    #[test]
    fn a_curves_key_dragged_past_its_bounds_is_held_and_comes_back() {
        let dir = TestDir::new("curve_bounds");
        let path = dir.write("fx/default_effects.ron", EFFECTS);
        let mut editor = editor(&dir, Some(&path));
        let alpha = r#"curve: "effects[0].emitters[0].alpha""#;
        run(
            &mut editor,
            &dir,
            &format!(
                r#"Begin("move a curve's key"), MoveCurveKey({alpha}, key: 1, at: 0.5, value: [0.5]), End"#
            ),
        );
        let (was, now) =
            ("alpha: [(0.0, 1.0), (0.5, 0.9), (1.0, 0.0)]", "alpha: [(0.0, 1.0), (0.5, 0.5), (1.0, 0.0)]");
        assert_same(&text_of(&editor), &EFFECTS.replacen(was, now, 1), "the key came back");
        sapphire_vfx::EffectLibrary::from_ron(&text_of(&editor)).expect("it reads");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), EFFECTS, "one step");
    }

    /// What the effects pane's drag of the flash's least lifetime far below 0 sends, held above 0: a thousandth,
    /// which reads, one step of undo (M6 T14's line review).
    #[test]
    fn a_layer_number_dragged_past_its_bounds_stays_within_them() {
        let dir = TestDir::new("effects_number_bounds");
        let path = dir.write("fx/default_effects.ron", EFFECTS);
        let mut editor = editor(&dir, Some(&path));
        let lifetime = r#"path: "effects[0].emitters[0].lifetime[0]""#;
        run(
            &mut editor,
            &dir,
            &format!(
                r#"Begin("edit a layer's lifetime, least"), SetProperty({lifetime}, value: "0.001"),
                End"#
            ),
        );
        assert!(text_of(&editor).contains("lifetime: (0.001, 0.1)"), "held above 0");
        sapphire_vfx::EffectLibrary::from_ron(&text_of(&editor)).expect("it reads");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), EFFECTS, "one step");
    }

    /// A bend's strength curve (`distortion?.strength`, through the optional field) takes a key's move, one step of
    /// undo: the effects pane kittest's twin (M6 T14).
    #[test]
    fn a_bends_strength_key_dragged_is_one_step_of_undo() {
        let dir = TestDir::new("effects_bend");
        let path = dir.write("fx/default_effects.ron", EFFECTS);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            r#"Begin("move a curve's key"),
            MoveCurveKey(curve: "effects[17].meshes[0].distortion?.strength", key: 1, at: 0.3, value: [0.06]), End"#,
        );
        assert!(text_of(&editor).contains("strength: [(0.0, 0.0), (0.3, 0.06), (1.0, 0.006)]"), "moved");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), EFFECTS, "one step");
    }

    /// A particle bend's strength curve (M6 N13, `render[0].strength`, through the render's variant) takes its first
    /// key's move and its last's, each one step of undo: the effects pane kittest's twin.
    #[test]
    fn a_particle_bends_strength_is_a_curve_in_the_effects_pane() {
        let dir = TestDir::new("effects_sprite_bend");
        let path = dir.write("fx/default_effects.ron", EFFECTS);
        let mut editor = editor(&dir, Some(&path));
        let shipped = sapphire_vfx::EffectLibrary::default_effects();
        let haze = shipped.effects().iter().position(|effect| effect.name == "heat_haze").expect("shipped");
        let moves = [
            (0, 0.0, "strength: [(0.0, 0.05), (1.0, 0.008)]"),
            (1, 1.0, "strength: [(0.0, 0.012), (1.0, 0.05)]"),
        ];
        for (key, at, moved) in moves {
            run(
                &mut editor,
                &dir,
                &format!(
                    r#"Begin("move a curve's key"),
                    MoveCurveKey(curve: "effects[{haze}].emitters[0].render[0].strength", key: {key}, at: {at:?}, value: [0.05]),
                    End"#
                ),
            );
            assert!(text_of(&editor).contains(moved), "moved: {moved}");
            run(&mut editor, &dir, "Undo");
            assert_same(&text_of(&editor), EFFECTS, "one step");
        }
    }

    /// A layer's number dragged, `Begin`, its moves and `End`, is one step of undo: T1's twin of the effects pane's
    /// drag of a number (M6 T14).
    #[test]
    fn a_layer_number_dragged_and_dropped_in_a_frame_is_one_step() {
        let dir = TestDir::new("effects_number");
        let path = dir.write("fx/default_effects.ron", EFFECTS);
        let mut editor = editor(&dir, Some(&path));
        let lifetime = r#"path: "effects[0].emitters[0].lifetime[1]""#;
        run(
            &mut editor,
            &dir,
            &format!(
                r#"Begin("edit a layer's lifetime, most"), SetProperty({lifetime}, value: "0.18"),
                SetProperty({lifetime}, value: "0.28"), End"#
            ),
        );
        assert!(text_of(&editor).contains("lifetime: (0.1, 0.28)"), "dropped there");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), EFFECTS, "one step");
    }

    /// A schema-5 library (the shipped one: forces, a collision, events) edits a v4 field in the effects pane and
    /// saves with everything else, its schema-5 fields among it, to the bit (M6 T14).
    #[test]
    fn a_schema_5_library_saves_its_new_fields_unmoved() {
        let dir = TestDir::new("effects_v5");
        let path = dir.write("default_effects.ron", EFFECTS);
        let mut editor = editor(&dir, Some(&path));
        let bounce = r#"curve: "effects[19].emitters[0].size""#;
        run(
            &mut editor,
            &dir,
            &format!(
                r#"PickEffect("spark_bounce"), MoveCurveKey({bounce}, key: 1, at: 1.0, value: [0.009]), Save"#
            ),
        );
        let (was, now) = ("size: [(0.0, 0.012), (1.0, 0.007)]", "size: [(0.0, 0.012), (1.0, 0.009)]");
        assert_eq!(EFFECTS.matches(was).count(), 1, "spark_bounce's sparks' size");
        assert!(EFFECTS.contains("collide: Some((bounce: 0.45, friction: 0.25))"));
        assert_same(&fs::read_to_string(&path).expect("saved"), &EFFECTS.replacen(was, now, 1), "saved");
    }

    /// The flash, as the effects pane's v5 kittests edit it (M6 N12).
    const FLASH: &str = "effects[0].emitters[0]";

    /// What the effects pane's "+ Noise", "+ LimitSpeed" and "Earlier 2" send: the flash's forces written whole,
    /// a step each (M6 N12).
    #[test]
    fn a_force_added_in_the_effects_pane_is_one_step() {
        let dir = TestDir::new("effects_force");
        let path = dir.write("fx/default_effects.ron", EFFECTS);
        let mut editor = editor(&dir, Some(&path));
        let (noise, limit) =
            ("Noise(strength: 1.0, frequency: 1.0, octaves: 1, drift: 0.0)", "LimitSpeed(max: 4.0)");
        run(
            &mut editor,
            &dir,
            &format!(
                r#"SetProperty(path: "{FLASH}.forces", value: "[{noise}]"),
                SetProperty(path: "{FLASH}.forces", value: "[{noise}, {limit}]"),
                SetProperty(path: "{FLASH}.forces", value: "[{limit}, {noise}]")"#
            ),
        );
        let library = sapphire_vfx::EffectLibrary::from_ron(&text_of(&editor)).expect("it reads");
        assert_eq!(library.effects()[0].emitters[0].forces[0], sapphire_vfx::Force::LimitSpeed { max: 4.0 });
        run(&mut editor, &dir, "Undo, Undo, Undo");
        assert_same(&text_of(&editor), EFFECTS, "a step each");
    }

    /// In commands the emitter typed is a step before the event's: the list written has it.
    #[test]
    fn an_event_added_keeps_the_emitter_being_typed() {
        let dir = TestDir::new("typed_then_event");
        let path = dir.write("fx/default_effects.ron", EFFECTS);
        let mut editor = editor(&dir, Some(&path));
        let read =
            |editor: &Editor| sapphire_vfx::EffectLibrary::from_ron(&text_of(editor)).expect("it reads");
        let at = read(&editor).names().position(|name| name == "debris_splash").expect("the splash");
        let events = format!("effects[{at}].emitters[0].events");
        let set =
            |path: String, value: &str| Command::SetProperty { path, value: value.to_owned() }.to_text();
        run(&mut editor, &dir, &set(format!("{events}[0].emitter"), "\"dust\""));
        let typed = text_of(&editor);
        let list = r#"[(on: Birth, emitter: "dust", inherit: 0.0), (on: Collide, emitter: "dust", inherit: 0.15), (on: Death, emitter: "flash", inherit: 0.0)]"#;
        run(&mut editor, &dir, &set(events, list));
        let library = read(&editor);
        let fired: Vec<&str> =
            library.effects()[at].emitters[0].events.iter().map(|event| event.emitter.as_str()).collect();
        assert_eq!(fired, ["dust", "dust", "flash"]);
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), &typed, "a step of its own");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), EFFECTS, "and the typed one before it");
    }

    /// What the effects pane's "Meets the ground" and "Ends where it lands" send, a step each (M6 N12).
    #[test]
    fn the_ground_turned_on_in_the_effects_pane_is_one_step() {
        let dir = TestDir::new("effects_ground");
        let path = dir.write("fx/default_effects.ron", EFFECTS);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            &format!(
                r#"SetOption(path: "{FLASH}.collide", on: true),
                SetProperty(path: "{FLASH}.collide?.dies", value: "true")"#
            ),
        );
        let library = sapphire_vfx::EffectLibrary::from_ron(&text_of(&editor)).expect("it reads");
        let ground = sapphire_vfx::Ground { dies: true, ..sapphire_vfx::Ground::default() };
        assert_eq!(library.effects()[0].emitters[0].collide, Some(ground));
        run(&mut editor, &dir, "Undo, Undo");
        assert_same(&text_of(&editor), EFFECTS, "a step each");
    }

    /// What the effects pane's "Casts a light" sends, on and off, a step each (M6 N13).
    #[test]
    fn a_light_cast_in_the_effects_pane_is_one_step() {
        let dir = TestDir::new("effects_light");
        let path = dir.write("fx/default_effects.ron", EFFECTS);
        let mut editor = editor(&dir, Some(&path));
        let light = "Some((color: (1.0, 0.6, 0.3), intensity: 4.0, radius: 4.0, over_life: [(0.0, 1.0), (0.8, \
                     1.0), (1.0, 0.0)]))";
        run(&mut editor, &dir, &format!(r#"SetProperty(path: "{FLASH}.point_light", value: "{light}")"#));
        let library = sapphire_vfx::EffectLibrary::from_ron(&text_of(&editor)).expect("it reads");
        assert_eq!(
            library.effects()[0].emitters[0].point_light,
            Some(sapphire_editor::effects::light_added())
        );
        run(&mut editor, &dir, &format!(r#"SetOption(path: "{FLASH}.point_light", on: false)"#));
        let library = sapphire_vfx::EffectLibrary::from_ron(&text_of(&editor)).expect("it reads");
        assert_eq!(library.effects()[0].emitters[0].point_light, None);
        run(&mut editor, &dir, "Undo, Undo");
        assert_same(&text_of(&editor), EFFECTS, "a step each");
    }

    /// What the effects pane's "Bends the picture" and "Bend Outward" send, a step each (M6 N13).
    #[test]
    fn a_bend_turned_on_in_the_effects_pane_is_one_step() {
        let dir = TestDir::new("effects_bend");
        let path = dir.write("fx/default_effects.ron", EFFECTS);
        let mut editor = editor(&dir, Some(&path));
        let bend = "Bend((bend: Shimmer, strength: [(0.0, 0.006), (1.0, 0.004)]))";
        run(&mut editor, &dir, &format!(r#"SetProperty(path: "{FLASH}.render", value: "{bend}")"#));
        let library = sapphire_vfx::EffectLibrary::from_ron(&text_of(&editor)).expect("it reads");
        let added = sapphire_vfx::Render::Bend(sapphire_editor::effects::bend_added());
        assert_eq!(library.effects()[0].emitters[0].render, added);
        let outward = "Bend((bend: Outward, strength: [(0.0, 0.006), (1.0, 0.004)]))";
        run(&mut editor, &dir, &format!(r#"SetProperty(path: "{FLASH}.render", value: "{outward}")"#));
        run(&mut editor, &dir, &format!(r#"SetProperty(path: "{FLASH}.render", value: "Sprite")"#));
        let library = sapphire_vfx::EffectLibrary::from_ron(&text_of(&editor)).expect("it reads");
        assert_eq!(library.effects()[0].emitters[0].render, sapphire_vfx::Render::Sprite);
        run(&mut editor, &dir, "Undo, Undo, Undo");
        assert_same(&text_of(&editor), EFFECTS, "a step each");
    }

    /// What the effects pane's "Stateless", "Wraps about its centre" and "Banded" send: the last refused by the
    /// library in its words (M6 N12).
    #[test]
    fn stateless_picked_in_the_effects_pane_wraps_and_is_one_step() {
        let dir = TestDir::new("effects_stateless");
        let path = dir.write("fx/default_effects.ron", EFFECTS);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            &format!(
                r#"PickVariant(path: "{FLASH}.sim", variant: "Stateless"),
                SetProperty(path: "{FLASH}.wrap", value: "Some((2.0, 2.0, 2.0))")"#
            ),
        );
        let wrapped = text_of(&editor);
        let why = refused(&mut editor, &format!(r#"PickVariant(path: "{FLASH}.light", variant: "Banded")"#));
        assert!(why.contains("a stateless emitter takes no banded light"), "{why}");
        assert_same(&text_of(&editor), &wrapped, "refused");
        run(&mut editor, &dir, "Undo, Undo");
        assert_same(&text_of(&editor), EFFECTS, "a step each");
    }

    /// What the effects pane's "Grows more opaque far off" sends, on, and off as one gesture with its far opacity
    /// back to 1 first, and the far opacity's row between, a step each; a far opacity past what the flash's opacity
    /// allows, and one with no line, refused by the library in its words with the text as it was (M6 line 51).
    #[test]
    fn a_far_opacity_set_in_the_effects_pane_is_one_step() {
        let dir = TestDir::new("effects_far");
        let path = dir.write("fx/default_effects.ron", EFFECTS);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            &format!(
                r#"PickVariant(path: "{FLASH}.sim", variant: "Stateless"),
                SetProperty(path: "{FLASH}.far_line", value: "Some((80.0, 140.0))"),
                SetProperty(path: "{FLASH}.far_alpha", value: "0.5")"#
            ),
        );
        let library = sapphire_vfx::EffectLibrary::from_ron(&text_of(&editor)).expect("it reads");
        let flash = &library.effects()[0].emitters[0];
        assert_eq!((flash.far_alpha, flash.far_line), (0.5, Some(sapphire_editor::effects::FAR_LINE)));
        let set = text_of(&editor);
        let why = refused(&mut editor, &format!(r#"SetProperty(path: "{FLASH}.far_alpha", value: "2.0")"#));
        assert!(why.contains("its opacity times `far_alpha` must be at most 1"), "{why}");
        assert_same(&text_of(&editor), &set, "refused");
        run(
            &mut editor,
            &dir,
            &format!(
                r#"Begin("turn off its far opacity"), SetProperty(path: "{FLASH}.far_alpha", value: "1.0"),
                SetOption(path: "{FLASH}.far_line", on: false), End"#
            ),
        );
        let library = sapphire_vfx::EffectLibrary::from_ron(&text_of(&editor)).expect("it reads");
        let flash = &library.effects()[0].emitters[0];
        assert_eq!((flash.far_alpha, flash.far_line), (1.0, None));
        let why = refused(&mut editor, &format!(r#"SetProperty(path: "{FLASH}.far_alpha", value: "0.5")"#));
        assert!(why.contains("a `far_alpha` other than 1 needs its far line"), "{why}");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), &set, "turned off as one step");
        run(&mut editor, &dir, "Undo, Undo, Undo");
        assert_same(&text_of(&editor), EFFECTS, "a step each");
    }

    /// What the effects pane's render picker sends (M6 N11): the flash drawn as a mesh particle, written whole, then
    /// its shape and its turning picked, a step each.
    #[test]
    fn a_render_picked_in_the_effects_pane_is_one_step() {
        let dir = TestDir::new("effects_render");
        let path = dir.write("fx/default_effects.ron", EFFECTS);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            &format!(
                r#"SetProperty(path: "{FLASH}.render", value: "Mesh(shape: Shard)"),
                PickVariant(path: "{FLASH}.render.shape", variant: "Petal"),
                PickVariant(path: "{FLASH}.render.align", variant: "Velocity")"#
            ),
        );
        let library = sapphire_vfx::EffectLibrary::from_ron(&text_of(&editor)).expect("it reads");
        let render = sapphire_vfx::Render::Mesh {
            shape: sapphire_vfx::MeshShape::Petal,
            spin: (0.0, 0.0),
            align: sapphire_vfx::MeshAlign::Velocity,
        };
        assert_eq!(library.effects()[0].emitters[0].render, render);
        run(&mut editor, &dir, "Undo, Undo, Undo");
        assert_same(&text_of(&editor), EFFECTS, "a step each");
    }

    /// What the effects pane's sheet picker sends for a sheet of the project's: the flash's sheet by its ID, one
    /// step (M6 N12).
    #[test]
    fn a_sheet_picked_in_the_effects_pane_is_one_step() {
        let dir = TestDir::new("effects_sheet_picker");
        let path = dir.write("fx/default_effects.ron", EFFECTS);
        let mut editor = editor(&dir, Some(&path));
        let sheet = "5e1f0c2a-7b3d-4e8a-9c61-2d4f8a0b7e13";
        run(&mut editor, &dir, &format!(r#"SetProperty(path: "{FLASH}.sheet", value: "Some(\"{sheet}\")")"#));
        let library = sapphire_vfx::EffectLibrary::from_ron(&text_of(&editor)).expect("it reads");
        assert_eq!(library.effects()[0].emitters[0].sheet, Some(sapphire_assets::AssetId::from_text(sheet)));
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), EFFECTS, "one step");
    }

    /// The twin of the kittest (M6 T11): with the refusals on, a spawner, the checkpoint and a patrol point dragged
    /// off the stand-in cook's navmesh and saved are each marked where they stand after one cook, with what the cook
    /// said, and each has a row in the problems pane; turned off, nothing is marked; dragged back and saved, the
    /// next cook clears them.
    #[test]
    fn the_cooks_refusals_are_marked_where_they_stand_until_moved_back() {
        let dir = TestDir::new("refusals");
        let path = dir.write("z/refusals.zone.ron", refusing_cook::ZONE);
        let mut editor = editor(&dir, Some(&path));
        editor.cook_with(Box::new(refusing_cook::RefusingCook { zone: path.clone() }));
        let cooks = |editor: &Editor| editor.cook_stats().map_or(0, |stats| stats.cooks);
        run(&mut editor, &dir, &format!("ShowRefusals(true), {}, Save", refusing_cook::drags(true)));
        editor.finish_cooks();
        assert_eq!(cooks(&editor), 1, "the one cook the save made");
        let overlay = editor.zone_overlay().expect("a zone");
        let labels: Vec<String> = overlay.refused.iter().map(|mark| mark.label.clone()).collect();
        assert_eq!(labels, refusing_cook::LABELS, "what the viewport labels each mark with");
        let marked: Vec<(Option<&str>, [f32; 3])> =
            overlay.refused.iter().map(|mark| (mark.field.as_deref(), mark.place.to_array())).collect();
        assert_eq!(
            marked,
            [
                (Some(refusing_cook::REFUSED[0]), [20.0, 0.0, 4.0]),
                (Some(refusing_cook::REFUSED[1]), [20.0, 0.0, -4.0]),
                (Some(refusing_cook::REFUSED[2]), [20.0, 0.0, 4.0]),
            ],
            "one cook, every one"
        );
        assert!(overlay.refused.iter().all(|mark| mark.message.contains("isn't on the navmesh")));
        let rows: Vec<Option<&str>> =
            editor.content_problems().iter().map(|problem| problem.at.field()).collect();
        assert_eq!(rows, refusing_cook::REFUSED.map(Some), "a row each");

        run(&mut editor, &dir, "ShowRefusals(false)");
        assert!(editor.zone_overlay().expect("a zone").refused.is_empty(), "off: nothing marked");
        run(&mut editor, &dir, "ShowRefusals(true)");
        assert_eq!(editor.zone_overlay().expect("a zone").refused.len(), 3, "on again: the same cook's");

        run(&mut editor, &dir, &format!("{}, Save", refusing_cook::drags(false)));
        editor.finish_cooks();
        assert_eq!(cooks(&editor), 2, "the next cook");
        assert_eq!(editor.cook_refusal(), None);
        assert!(editor.zone_overlay().expect("a zone").refused.is_empty(), "the next cook clears them");
        assert!(editor.content_problems().is_empty(), "{:?}", editor.content_problems());
        assert_same(&file(&path), refusing_cook::ZONE, "dragged back to the bytes it started from");
    }

    /// The twin of the kittest (M6 T11): four refused after one cook are four marks and four problems, which the
    /// pane lists three of and says how many more.
    #[test]
    fn past_three_refusals_the_pane_says_how_many_more() {
        let dir = TestDir::new("refusals_more");
        let path = dir.write("z/refusals.zone.ron", refusing_cook::ZONE);
        let mut editor = editor(&dir, Some(&path));
        editor.cook_with(Box::new(refusing_cook::RefusingCook { zone: path.clone() }));
        let west = r#"SetProperty(path: "spawners[\"west\"].position[0]", value: "20.0")"#;
        run(&mut editor, &dir, &format!("ShowRefusals(true), {west}, {}, Save", refusing_cook::drags(true)));
        editor.finish_cooks();
        let fields: Vec<Option<String>> =
            editor.zone_overlay().expect("a zone").refused.iter().map(|mark| mark.field.clone()).collect();
        let mut every = vec![Some("spawners[0]".to_owned())];
        every.extend(refusing_cook::REFUSED.map(|field| Some(field.to_owned())));
        assert_eq!(fields, every, "four marks");
        assert_eq!(editor.content_problems().len(), 4, "the problems pane has every one");
    }

    /// M6 T11: colliders the zone names that no file holds aren't looked for again by a frame with the toggle left
    /// on, nor by an edit of the zone (a spawner dragged), which names the same colliders.
    #[test]
    fn colliders_no_file_holds_are_looked_for_by_no_frame_and_no_zone_edit() {
        let dir = TestDir::new("no_colliders");
        let path = dir.write("z/refusals.zone.ron", refusing_cook::ZONE);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, "ShowColliders(true)");
        assert!(editor.zone_overlay().expect("a zone").colliders.is_none());
        assert!(editor.colliders_trouble().is_some(), "says why");
        let scans = editor.documents().scans();
        for _ in 0..5 {
            editor.zone_overlay();
        }
        assert_eq!(editor.documents().scans(), scans, "no frame looks again");
        for x in ["1.0", "2.0", "3.0"] {
            let drag = format!(r#"SetProperty(path: "spawners[\"lost\"].position[0]", value: "{x}")"#);
            run(&mut editor, &dir, &drag);
            editor.zone_overlay();
        }
        assert_eq!(editor.documents().scans(), scans, "a drag looks at the content tree no more");
        assert!(editor.colliders_trouble().is_some());
    }

    /// M6 T11: colliders found are cooked once a revision of theirs: a zone edit (a spawner dragged) keeps their
    /// shapes, the same list, and an edit of the colliders made while the zone stays current (as a placement's drag
    /// moves them) makes them again.
    #[test]
    fn a_zone_edit_keeps_its_colliders_shapes_and_a_colliders_edit_makes_them_again() {
        let dir = TestDir::new("kept_colliders");
        let path = dir.write("z/refusals.zone.ron", refusing_cook::ZONE);
        dir.write("z/refusals.colliders.ron", refusing_cook::COLLIDERS);
        dir.write("z/refusals.colliders.ron.meta", &refusing_cook::colliders_meta());
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, "ShowColliders(true)");
        let shapes = |editor: &mut Editor| editor.zone_overlay().expect("a zone").colliders.expect("found");
        let first = shapes(&mut editor);
        assert_eq!(first.count(), 1);
        run(&mut editor, &dir, r#"SetProperty(path: "spawners[\"lost\"].position[0]", value: "1.0")"#);
        assert!(std::sync::Arc::ptr_eq(&first, &shapes(&mut editor)), "a zone edit keeps them");
        let id: sapphire_serialize::AssetId = refusing_cook::COLLIDERS_ID.parse().expect("an ID");
        let west: sapphire_document::PropertyPath =
            r#"colliders["west"].position[1]"#.parse().expect("a path");
        let opened = editor.documents_mut().any_mut(id).expect("opened to be drawn");
        opened.set_ron("lower", &west, "-0.4").expect("an edit of the colliders");
        assert!(!std::sync::Arc::ptr_eq(&first, &shapes(&mut editor)), "a colliders edit makes them again");
    }

    /// M6 T11: colliders written after the zone named them are found at the set's next look at the content tree,
    /// with no edit of the zone.
    #[test]
    fn colliders_written_later_are_found_at_the_next_look() {
        let dir = TestDir::new("later_colliders");
        let path = dir.write("z/refusals.zone.ron", refusing_cook::ZONE);
        assert!(refusing_cook::ZONE.contains(refusing_cook::COLLIDERS_ID), "the ID the zone names");
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, "ShowColliders(true)");
        assert!(editor.zone_overlay().expect("a zone").colliders.is_none(), "none yet");
        dir.write("z/refusals.colliders.ron", refusing_cook::COLLIDERS);
        dir.write("z/refusals.colliders.ron.meta", &refusing_cook::colliders_meta());
        editor.poll(6.0);
        editor.settle_roots();
        let found = editor.zone_overlay().expect("a zone").colliders;
        assert!(found.is_some_and(|shapes| shapes.count() == 1), "{:?}", editor.colliders_trouble());
    }

    /// The weather fixture in `dir`, the presets and the cave biome's look beside it: the zone's path.
    fn weather_day(dir: &TestDir) -> PathBuf {
        dir.write("w/presets.weather.ron", PRESETS);
        dir.write("w/cave_day.ron", CAVE_DAY);
        dir.write("w/weather_day.zone.ron", WEATHER_DAY)
    }

    #[test]
    fn weather_refreshes_a_closed_library_even_at_the_same_hour() {
        use sapphire_tod::weather::TemperatureKey;
        let dir = TestDir::new("closed_weather");
        let mut editor = editor(&dir, Some(&weather_day(&dir)));
        let cold = |editor: &mut Editor| {
            editor
                .weather_scrub()
                .unwrap()
                .unwrap()
                .states
                .states()
                .iter()
                .filter(|state| state.temperature == Some(TemperatureKey::Cold))
                .count()
        };
        let old = cold(&mut editor);
        let changed = PRESETS.replacen("temperature: Mild", "temperature: Cold", 1);
        let path = dir.write("w/presets.weather.ron", &changed);
        editor.poll(10.0);
        assert_eq!(cold(&mut editor), old + 1);
        fs::write(&path, "incomplete").unwrap();
        editor.poll(20.0);
        assert!(editor.weather_scrub().unwrap().is_err());
        fs::write(&path, PRESETS).unwrap();
        editor.poll(30.0);
        assert_eq!(cold(&mut editor), old);
        run(
            &mut editor,
            &dir,
            r#"Open("w/presets.weather.ron"),
            SetProperty(path:"states[1].look?.keys[2].time",value:"13.0")"#,
        );
        fs::write(&path, changed).unwrap();
        editor.poll(40.0);
        assert_eq!(cold(&mut editor), old, "the open dirty library wins");
    }

    /// The look of the volume the scrub stands in, read from its file while it isn't open, is read again once that
    /// changes: broken it's said, and mended the refusal goes.
    #[test]
    fn a_closed_volume_look_follows_its_file() {
        let dir = TestDir::new("closed_volume_look");
        let mut editor = editor(&dir, Some(&weather_day(&dir)));
        run(&mut editor, &dir, r#"WeatherStand(Some("cave"))"#);
        let exposure = |editor: &mut Editor| {
            let scrubbed = editor.weather_scrub().expect("a scrub").ok()?;
            Some(scrubbed.over.as_ref().expect("the cave").1.keys()[0].exposure.expect("its exposure"))
        };
        assert_eq!(exposure(&mut editor), Some(1.2));
        let changed = CAVE_DAY.replacen("exposure: 1.2", "exposure: 0.5", 1);
        assert_ne!(changed, CAVE_DAY);
        let path = dir.write("w/cave_day.ron", &changed);
        editor.poll(10.0);
        assert_eq!(exposure(&mut editor), Some(0.5), "changed on disk");
        fs::write(&path, "incomplete").expect("a broken look");
        editor.poll(20.0);
        assert_eq!(exposure(&mut editor), None, "it doesn't read");
        fs::write(&path, CAVE_DAY).expect("the look mended");
        editor.poll(30.0);
        assert_eq!(exposure(&mut editor), Some(1.2), "mended");
    }

    #[test]
    fn weather_replay_follows_the_last_zone_even_without_pane_draws() {
        for reverse in [false, true] {
            let dir = TestDir::new("weather_pair");
            let a = weather_day(&dir);
            let b = dir.write(
                "w/b.zone.ron",
                &WEATHER_DAY.replace("\"rain\"", "\"storm\"").replace("peak", "ridge"),
            );
            let (first, second, stand, state) =
                if reverse { (b, a, "peak", "rain") } else { (a, b, "ridge", "storm") };
            let mut live = editor(&dir, Some(&first));
            live.record_to(dir.0.join(format!("session{SCRIPT_SUFFIX}")));
            live.weather_scrub().unwrap().unwrap();
            live.run(Command::Open(second.clone())).unwrap();
            live.weather_scrub().unwrap().unwrap();
            run(&mut live, &dir, r#"Open("w/presets.weather.ron"), WeatherScrub(13.0)"#);
            let drawn = live.weather_scrub().unwrap().unwrap();
            assert_eq!(drawn.weather_state(), state);
            let mut again = editor(&dir, None);
            again.run_script(live.recorded().unwrap()).unwrap();
            let replay = again.weather_scrub().unwrap().unwrap();
            assert_eq!((replay.blend, replay.shares), (drawn.blend, drawn.shares));
            assert_eq!(again.weather_capture(), live.weather_capture());
            again.run(Command::WeatherStand(Some(stand.into()))).unwrap();
            again.run(Command::WeatherStand(None)).unwrap();
            again.run(Command::Open(second)).unwrap();
            run(&mut again, &dir, r#"Close, Open("w/presets.weather.ron")"#);
            assert_ne!(again.weather_scrub().unwrap().unwrap().weather_state(), state);
        }
    }

    /// The twin of a state picked on the weather pane: `WeatherState` scrubs it all day, and a name the library hasn't
    /// is refused.
    #[test]
    fn a_weather_state_picked_is_recorded_and_replays() {
        let dir = TestDir::new("weather_state");
        let path = dir.write("w/presets.weather.ron", PRESETS);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, r#"WeatherState("drizzle")"#);
        let blend = editor.weather_scrub().expect("a scrub").expect("it reads").blend;
        assert_eq!(blend.to, 2, "drizzle, all day");
        let why = refused(&mut editor, r#"WeatherState("sleet")"#);
        assert!(why.contains("sleet"), "{why}");
        assert_same(&text_of(&editor), PRESETS, "picking edits nothing");
    }

    /// The twin of the weather pane's key drag: the drag's frames as one step, which the stage takes.
    #[test]
    fn a_weather_states_key_dragged_is_one_step_of_undo() {
        let dir = TestDir::new("weather_key");
        let path = dir.write("w/presets.weather.ron", PRESETS);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            r#"Begin("move a key of the day"), SetProperty(path: "states[1].look?.keys[2].time", value: "12.5"),
            SetProperty(path: "states[1].look?.keys[2].time", value: "13.0"), End"#,
        );
        let look = editor.viewport_frame().look.expect("the look-dev stage").look.clone();
        let states = &look.weather.as_ref().expect("the weather's").states;
        assert_eq!(states.states()[1].look.as_ref().expect("a partial day").keys()[2].time, 13.0);
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), PRESETS, "one step of undo");
    }

    #[test]
    fn a_slots_choice_weighted_on_the_weather_pane_is_one_step() {
        let dir = TestDir::new("weather_weight");
        let mut editor = editor(&dir, Some(&weather_day(&dir)));
        run(
            &mut editor,
            &dir,
            r#"Begin("weigh a slot's choice"),
            SetProperty(path: "weather_plan?.schedule[0].states[0].weight", value: "5"), End"#,
        );
        let weighted =
            WEATHER_DAY.replacen("(state: \"clear\", weight: 3)", "(state: \"clear\", weight: 5)", 1);
        assert_same(&text_of(&editor), &weighted, "the weight");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), WEATHER_DAY, "one step of undo");
    }

    /// The twin of the region's kittest, which also names a region the zone has, and refuses one it already has and
    /// a stand it hasn't.
    #[test]
    fn a_weather_region_added_and_moved_is_a_step_each() {
        let dir = TestDir::new("weather_region");
        let mut editor = editor(&dir, Some(&weather_day(&dir)));
        run(&mut editor, &dir, r#"AddWeatherRegion(name: "region-1", state: "clear", at: (0.0, 0.0, 0.0))"#);
        let added = text_of(&editor);
        assert!(added.contains("name: \"region-1\""), "{added}");
        run(
            &mut editor,
            &dir,
            r#"Begin("move a weather region"),
            SetProperty(path: "weather_plan?.regions[\"region-1\"].position[0]", value: "2.0"), End"#,
        );
        assert!(text_of(&editor).contains("position: (2.0, 0.0, 0.0)"), "{}", text_of(&editor));
        run(
            &mut editor,
            &dir,
            r#"SelectObjects([(document: "w/weather_day.zone.ron", path: "weather_plan?.regions[\"peak\"]")])"#,
        );
        let picked: Vec<String> = editor.selection().iter().map(|picked| picked.path.to_string()).collect();
        assert_eq!(picked, ["weather_plan?.regions[\"peak\"]"]);
        let why =
            refused(&mut editor, r#"AddWeatherRegion(name: "peak", state: "snow", at: (0.0, 0.0, 0.0))"#);
        assert!(why.contains("peak"), "{why}");
        let why = refused(&mut editor, r#"WeatherStand(Some("nowhere"))"#);
        assert!(why.contains("nowhere"), "{why}");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), &added, "the move, one step");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), WEATHER_DAY, "the region, another");
    }

    /// The twin of the stand that's gone: the scrub fails with the words the pane shows.
    #[test]
    fn a_weather_pane_standing_nowhere_known_says_so() {
        let dir = TestDir::new("weather_stand_gone");
        let mut editor = editor(&dir, Some(&weather_day(&dir)));
        run(
            &mut editor,
            &dir,
            r#"AddWeatherRegion(name: "region-1", state: "clear", at: (0.0, 0.0, 0.0)), WeatherStand(Some("region-1"))"#,
        );
        assert!(editor.weather_scrub().expect("a scrub").is_ok());
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), WEATHER_DAY, "the region");
        let why = editor.weather_scrub().expect("a scrub").expect_err("no such stand");
        assert!(why.contains("no matching weather stand called \"region-1\""), "{why}");
    }

    #[test]
    fn a_region_and_a_volume_with_one_name_have_separate_weather_stands() {
        let dir = TestDir::new("weather_stands");
        let mut editor = editor(&dir, Some(&weather_day(&dir)));
        run(&mut editor, &dir, r#"AddWeatherRegion(name: "cave", state: "snow", at: (100.0, 0.0, 0.0))"#);
        let why = refused(&mut editor, r#"WeatherStand(Some("cave"))"#);
        assert!(why.contains("Region") && why.contains("Volume"), "{why}");
        run(&mut editor, &dir, r#"WeatherStandAt(kind: Region, name: "cave")"#);
        let region = editor.weather_scrub().unwrap().unwrap();
        assert!(region.over.is_none());
        assert_eq!(region.blend.to, 5);
        run(&mut editor, &dir, r#"WeatherStandAt(kind: Volume, name: "cave")"#);
        let volume = editor.weather_scrub().unwrap().unwrap();
        assert!(volume.over.as_ref().is_some_and(|(path, _)| path.ends_with("cave_day.ron")));
        assert_ne!(volume.blend.to, 5);
    }

    /// The twin of the scrub's kittest: halfway through the change into the rain, then in the peak's snow, and in the
    /// cave's light, the stage showing each and nothing edited.
    #[test]
    fn a_click_on_the_weather_day_scrubs_to_its_hour() {
        let dir = TestDir::new("weather_scrub");
        let mut editor = editor(&dir, Some(&weather_day(&dir)));
        run(&mut editor, &dir, r#"Open("w/presets.weather.ron"), WeatherScrub(10.25)"#);
        let scrubbed = editor.weather_scrub().expect("a scrub").expect("it reads");
        let live: Vec<_> = scrubbed.blend.live().collect();
        assert_eq!(live.len(), 2, "mid-change: {live:?}");
        assert_eq!(live[1].0, 3, "into the rain");
        assert!((scrubbed.blend.weight - 0.5).abs() < 1e-3, "halfway: {:?}", scrubbed.blend);
        let look = editor.viewport_frame().look.expect("the look-dev stage").look.clone();
        assert_eq!(look.weather.as_ref().expect("the weather's").blend, scrubbed.blend);
        run(&mut editor, &dir, r#"WeatherStand(Some("peak"))"#);
        let snow = editor.weather_scrub().expect("a scrub").expect("it reads");
        assert_eq!((snow.blend.from, snow.blend.to), (Some(5), 5), "the peak's snow, settled");
        run(&mut editor, &dir, r#"WeatherStand(Some("cave"))"#);
        let cave = editor.weather_scrub().expect("a scrub").expect("it reads");
        assert!(
            cave.over.as_ref().is_some_and(|(path, _)| path.ends_with("cave_day.ron")),
            "the cave's light"
        );
        assert_eq!(cave.blend, scrubbed.blend, "the plan's weather under it");
        let day =
            |args: Vec<String>| args.iter().position(|arg| arg == "--day").map(|at| args[at + 1].clone());
        let saved = editor.weather_capture().expect("a scrub").expect("the presets, the look saved");
        assert!(day(saved).is_some_and(|path| path.ends_with("cave_day.ron")), "the cave's look by its file");
        // The cave's look edited on the look pane shows over the town when the library is current again, and the
        // pane prints no command, whose --day would read the file, until it's saved.
        run(
            &mut editor,
            &dir,
            r#"Open("w/cave_day.ron"), SetProperty(path: "keys[0].exposure?", value: "0.4"), Open("w/presets.weather.ron")"#,
        );
        let edited = editor.weather_scrub().expect("a scrub").expect("it reads");
        let exposure = |scrubbed: &Scrubbed| scrubbed.over.as_ref().expect("the cave").1.keys()[0].exposure;
        assert_eq!((exposure(&cave), exposure(&edited)), (Some(1.2), Some(0.4)), "the look as edited");
        let why = editor.weather_capture().expect("a scrub").expect_err("unsaved");
        assert!(why.contains("cave_day.ron") && why.contains("save it first"), "{why}");
        // A second edit of the look, open already, shows too.
        run(
            &mut editor,
            &dir,
            r#"Open("w/cave_day.ron"), SetProperty(path: "keys[0].exposure?", value: "0.6"), Open("w/presets.weather.ron")"#,
        );
        let again = editor.weather_scrub().expect("a scrub").expect("it reads");
        assert_eq!(exposure(&again), Some(0.6), "the look edited again");
        run(&mut editor, &dir, r#"Open("w/cave_day.ron"), Save, Open("w/presets.weather.ron")"#);
        let saved = editor.weather_capture().expect("a scrub").expect("the look saved");
        assert!(day(saved).is_some_and(|path| path.ends_with("cave_day.ron")), "the saved look's file");
        // Only the stood look's edits hold the command back: the zone's don't.
        run(
            &mut editor,
            &dir,
            r#"Open("w/weather_day.zone.ron"), SetProperty(path: "weather_plan?.schedule[0].states[0].weight", value: "5")"#,
        );
        assert!(editor.current().expect("the zone").is_dirty(), "the zone edited");
        run(&mut editor, &dir, r#"Open("w/presets.weather.ron")"#);
        editor.weather_capture().expect("a scrub").expect("the zone's edits don't hold it back");
        assert_same(&text_of(&editor), PRESETS, "scrubbing edits nothing");
    }

    /// The presets edited and saved, then edited back and saved, are their bytes again (M6 Y8): each save writes the
    /// document as it reads, so a model that respelled anything would show here. The fuzz holds every field's edit
    /// and undo to the bytes beside it.
    #[test]
    fn the_weather_presets_save_their_bytes() {
        let dir = TestDir::new("weather_bytes");
        let path = dir.write("presets.weather.ron", PRESETS);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, r#"SetProperty(path: "states[1].wind?.strength", value: "1.3"), Save"#);
        assert_ne!(file(&path), PRESETS, "the edit saved");
        run(&mut editor, &dir, r#"SetProperty(path: "states[1].wind?.strength", value: "1.2"), Save"#);
        assert_same(&file(&path), PRESETS, "edited back and saved");
    }

    /// The grove of `foliage_cook` in `dir`, cooked if `cooked`, open on the foliage pane, for the foliage pane's
    /// twins (M6 G7).
    fn on_the_grove(dir: &TestDir, cooked: bool) -> (Editor, foliage_cook::Grove) {
        let grove = foliage_cook::Grove::new(&dir.0);
        if cooked {
            grove.cook();
        }
        let mut editor = foliage_cook::editor(&grove);
        run(&mut editor, dir, "OpenPane(Foliage)");
        (editor, grove)
    }

    #[test]
    fn the_brush_button_starts_with_something_the_zone_has() {
        let dir = TestDir::new("brush_modes");
        let grove = foliage_cook::Grove::on_terrain(&dir.0);
        let mut editor = foliage_cook::editor(&grove);
        run(
            &mut editor,
            &dir,
            r#"Open("content/g/grove.zone.ron"),
            Brush(Some((paints: Terrain(Raise(0.5)), radius:4.0, strength:0.5, falloff:0.5)))"#,
        );
        assert!(editor.brush().is_some());
        run(
            &mut editor,
            &dir,
            r#"Brush(None), SetProperty(path:"terrain",value:"None"),
            Brush(Some((paints:Foliage(kind:"oak",density:0), radius:4.0, strength:0.5, falloff:0.5)))"#,
        );
        assert!(matches!(editor.brush().unwrap().paints, sapphire_editor::brush::Paints::Foliage { .. }));
    }

    #[test]
    fn the_next_rule_name_skips_wall_strokes() {
        let dir = TestDir::new("wall_rule");
        let text = foliage_cook::with_rule_wall();
        let grove = foliage_cook::Grove::with(&dir.0, &text);
        let mut editor = foliage_cook::editor(&grove);
        let why = refused(&mut editor, r#"AddFoliageRule(name:"rule 3", kind:"oak")"#);
        assert!(why.contains("rule 3"), "{why}");
        run(&mut editor, &dir, r#"AddFoliageRule(name:"rule 4", kind:"oak")"#);
        assert!(text_of(&editor).contains(r#"name: "rule 4""#));
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), &text, "the wall remains");
    }

    #[test]
    fn displaying_water_leaves_the_river_and_wave_directions_alone() {
        let dir = TestDir::new("water_display");
        let shore = water_cook::Shore::new(&dir.0);
        let zone = water_cook::ZONE.replace("width: 4.0", "width: 120.0");
        let material = water_cook::MATERIAL.replace("(1.0, 0.0)", "(1.0, -0.0002)");
        fs::write(&shore.zone, &zone).unwrap();
        fs::write(&shore.material, &material).unwrap();
        let mut editor = water_cook::editor(&shore);
        run(
            &mut editor,
            &dir,
            r#"OpenPane(Water),
            SetProperty(path:"water[\"brook\"].shape.points[0].width", value:"130.0"), Undo"#,
        );
        draw(&mut editor);
        assert_same(&text_of(&editor), &zone, "river");
        assert!(editor.history_labels().1.is_some());
        run(&mut editor, &dir, r#"Open("content/w/pond.material.ron")"#);
        draw(&mut editor);
        assert_same(&text_of(&editor), &material, "waves");
        run(
            &mut editor,
            &dir,
            r#"Open("content/w/shore.zone.ron"),
            PlaceWaterProbe(body:"pond", at:(16.0,3.0,14.0)), Undo"#,
        );
        assert_same(&text_of(&editor), &zone, "probe");
    }

    #[test]
    fn typing_a_heading_does_not_feed_back_rounded_components() {
        let dir = TestDir::new("water_heading");
        let shore = water_cook::Shore::new(&dir.0);
        let mut editor = water_cook::editor(&shore);
        let [x, z] = sapphire_editor::water::direction(123.4, [1.0, 0.0]);
        run(
            &mut editor,
            &dir,
            &format!(
                r#"Open("content/w/pond.material.ron"), Begin("turn a wave"),
            SetProperty(path:"waves.gerstner[0].direction[0]",value:"{x:?}"),
            SetProperty(path:"waves.gerstner[0].direction[1]",value:"{z:?}"), End"#
            ),
        );
        let material =
            sapphire_serialize::from_ron::<sapphire_assets::material::WaterMaterial>(&text_of(&editor))
                .unwrap();
        assert_eq!(material.waves.gerstner[0].direction, [x, z]);
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), water_cook::MATERIAL, "one turn");
    }

    /// The kittest's Escape is `Cancel`, after a turn set and saved.
    #[test]
    fn a_heading_being_typed_is_an_edit_and_goes_into_a_save() {
        let dir = TestDir::new("water_heading_saved");
        let shore = water_cook::Shore::new(&dir.0);
        let turned = water_cook::MATERIAL.replace("(1.0, 0.0)", "(0.0, 1.0)");
        let mut editor = water_cook::editor(&shore);
        let turn = |x: f32, z: f32| {
            format!(
                r#"Begin("turn a wave"),
                SetProperty(path:"waves.gerstner[0].direction[0]",value:"{x:?}"),
                SetProperty(path:"waves.gerstner[0].direction[1]",value:"{z:?}")"#
            )
        };
        run(&mut editor, &dir, &format!(r#"Open("content/w/pond.material.ron"), {}, Save"#, turn(0.0, 1.0)));
        assert_same(&file(&shore.material), &turned, "saved");
        assert!(!editor.is_dirty());
        run(&mut editor, &dir, &format!("{}, Cancel", turn(0.6, 0.8)));
        assert_same(&text_of(&editor), &turned, "taken back to the save");
        assert!(!editor.is_dirty());
    }

    #[test]
    fn the_water_pane_can_start_from_a_dry_zone() {
        let dir = TestDir::new("start_water");
        let shore = water_cook::Shore::new(&dir.0);
        fs::write(&shore.zone, water_cook::DRY).unwrap();
        let mut editor = water_cook::editor(&shore);
        run(
            &mut editor,
            &dir,
            &format!(
                r#"AddEntry("water"),
            SetProperty(path:"water[\"water1\"].material", value:"Some(\"{}\")"),
            PickVariant(path:"water[\"water1\"].shape",variant:"River"),
            AddEntry("water[\"water1\"].shape.points"),
            SetOption(path:"instances[\"boat\"].floats",on:true)"#,
                water_cook::MATERIAL_ID
            ),
        );
        let zone = sapphire_zone::ZoneDocument::from_ron(&text_of(&editor)).unwrap();
        assert!(zone.instances[0].floats.is_some() && zone.water[0].material.is_some());
        assert!(
            matches!(&zone.water[0].shape, sapphire_zone::WaterShape::River { points } if points.len() == 3)
        );
        run(
            &mut editor,
            &dir,
            r#"Open("content/w/pond.material.ron"),
            AddEntry("waves.gerstner"), AddEntry("waves.details")"#,
        );
        assert!(editor.water_problems().is_empty());
    }

    /// The twin of the foliage pane's Viewport row: `FoliageView` sets what the viewport shows of the cell.
    #[test]
    fn the_foliage_view_picked_is_recorded_and_replays() {
        let dir = TestDir::new("foliage_view");
        let (mut editor, _grove) = on_the_grove(&dir, false);
        run(&mut editor, &dir, "FoliageView(level: Some(2), proxies: true)");
        let shown = editor.foliage_view();
        assert_eq!((shown.level, shown.proxies), (Some(2), true));
        let why = refused(&mut editor, "FoliageView(level: Some(4), proxies: false)");
        assert!(why.contains("LOD4"), "{why}");
        assert_same(&text_of(&editor), foliage_cook::GROVE, "picking edits nothing");
    }

    /// The twin of a rule's density typed on the foliage pane: one step.
    #[test]
    fn a_foliage_rules_density_typed_is_one_step_of_undo() {
        let dir = TestDir::new("foliage_density");
        let (mut editor, _grove) = on_the_grove(&dir, false);
        run(&mut editor, &dir, r#"SetProperty(path: "rules[1].per_100m2", value: "12.0")"#);
        let typed = foliage_cook::GROVE.replacen("per_100m2: 20.0", "per_100m2: 12.0", 1);
        assert_same(&text_of(&editor), &typed, "typed");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), foliage_cook::GROVE, "one step");
    }

    /// The twin of a rule added on the foliage pane and taken out: a step each.
    #[test]
    fn a_foliage_rule_added_and_removed_is_a_step_each() {
        let dir = TestDir::new("foliage_rule");
        let (mut editor, _grove) = on_the_grove(&dir, false);
        run(&mut editor, &dir, r#"AddFoliageRule(name: "rule 3", kind: "oak")"#);
        let added = text_of(&editor);
        assert!(added.contains("name: \"rule 3\""), "{added}");
        let why = refused(&mut editor, r#"AddFoliageRule(name: "rule 3", kind: "oak")"#);
        assert!(why.contains("called \"rule 3\" already"), "{why}");
        let why = refused(&mut editor, r#"AddFoliageRule(name: "rule 4", kind: "birch")"#);
        assert!(why.contains("`birch` isn't one of the document's kinds"), "{why}");
        run(&mut editor, &dir, r#"RemoveEntry("rules[2]")"#);
        assert!(!text_of(&editor).contains("rule 3"));
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), &added, "the removal, one step");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), foliage_cook::GROVE, "the rule, another");
    }

    /// The twin of a cell picked on the foliage pane: its plan is the cooked set's, read back.
    #[test]
    fn a_cell_picked_on_the_foliage_pane_shows_its_cooked_plan() {
        let dir = TestDir::new("foliage_cell");
        let (mut editor, grove) = on_the_grove(&dir, true);
        run(&mut editor, &dir, "FoliageCell(Some((0, 0)))");
        draw(&mut editor);
        let (shown, cell, _) =
            editor.foliage_plan().unwrap_or_else(|| panic!("{:?}", editor.foliage_trouble()));
        assert_eq!([cell.x, cell.z], [0, 0]);
        assert!(
            shown == &foliage_cook::plan_of(&grove, cell, shown.size),
            "the pane's plan is the cooked set's"
        );
    }

    /// The twin of a picked cell the next cook places nothing in.
    #[test]
    fn a_picked_foliage_cell_the_cook_no_longer_has_gives_way_to_its_first() {
        let dir = TestDir::new("foliage_cell_gone");
        let (mut editor, grove) = on_the_grove(&dir, true);
        editor.cook_with(Box::new(foliage_cook::StandIn(grove)));
        let shown = |editor: &mut Editor| {
            draw(editor);
            let trouble = editor.foliage_trouble();
            let (_, cell, _) = editor.foliage_plan().unwrap_or_else(|| panic!("a plan: {trouble:?}"));
            [cell.x, cell.z]
        };
        run(&mut editor, &dir, "FoliageCell(Some((1, 1)))");
        assert_eq!(shown(&mut editor), [1, 1]);
        run(
            &mut editor,
            &dir,
            r#"SetProperty(path: "layers[0].outlines",
                value: "[[(-40.0, -40.0), (-1.0, -40.0), (-1.0, -1.0), (-40.0, -1.0)]]"), SaveAll"#,
        );
        editor.finish_cooks();
        assert_eq!(shown(&mut editor), [-2, -2], "the cook's first cell");
        run(&mut editor, &dir, "FoliageCell(Some((-1, -1)))");
        assert_eq!(shown(&mut editor), [-1, -1]);
    }

    /// The twin of a stroke dragged on the foliage plan: one step across the document and its new tile.
    #[test]
    fn a_stroke_dragged_on_the_foliage_plan_is_one_step_of_undo() {
        let dir = TestDir::new("foliage_stroke");
        let (mut editor, _grove) = on_the_grove(&dir, true);
        let stroke =
            r#"FoliageStroke(kind: "oak", from: (8.0, 16.0), to: (24.0, 16.0), radius: 4.0, density: 0)"#;
        run(&mut editor, &dir, stroke);
        let stroked = text_of(&editor);
        let tiles = foliage_cook::tiles_of(&stroked);
        assert_eq!(tiles.iter().map(|(cell, _)| *cell).collect::<Vec<_>>(), [[0, 0]]);
        let tile = tiles[0].1;
        let bytes =
            |editor: &Editor| editor.documents().binary(tile).expect("the tile open").bytes().to_vec();
        let painted = bytes(&editor);
        let fresh = sapphire_zone::foliage::edit::new_tile(
            foliage_cook::GRID,
            sapphire_zone::grid::CellCoord { x: 0, z: 0 },
        );
        assert_ne!(painted, fresh, "painted");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), foliage_cook::GROVE, "one step");
        assert_eq!(bytes(&editor), fresh, "the tile too");
        run(&mut editor, &dir, "Redo");
        assert_same(&text_of(&editor), &stroked, "redone");
        assert_eq!(bytes(&editor), painted, "the tile too");
        let why = refused(
            &mut editor,
            r#"FoliageStroke(kind: "birch", from: (0.0, 0.0), to: (1.0, 0.0), radius: 2.0, density: 0)"#,
        );
        assert!(why.contains("`birch` isn't one of the document's kinds"), "{why}");
    }

    /// The kittest's Escape is `Cancel`, after the stroke.
    #[test]
    fn escape_mid_drag_drops_a_foliage_stroke() {
        let dir = TestDir::new("foliage_escape");
        let (mut editor, _grove) = on_the_grove(&dir, true);
        run(
            &mut editor,
            &dir,
            r#"Begin("paint foliage"),
            FoliageStroke(kind: "oak", from: (8.0, 16.0), to: (24.0, 16.0), radius: 4.0, density: 0), Cancel"#,
        );
        assert_same(&text_of(&editor), foliage_cook::GROVE, "taken back");
        assert!(!editor.is_dirty());
    }

    /// The kittest's dropped dab sends nothing; its click is a stroke that stays where it starts, one step.
    #[test]
    fn escape_before_a_foliage_clicks_release_drops_its_dab() {
        let dir = TestDir::new("foliage_escape_click");
        let (mut editor, _grove) = on_the_grove(&dir, true);
        run(
            &mut editor,
            &dir,
            r#"FoliageStroke(kind: "oak", from: (16.0, 16.0), to: (16.0, 16.0), radius: 4.0, density: 0)"#,
        );
        assert_ne!(text_of(&editor), foliage_cook::GROVE, "dabbed");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), foliage_cook::GROVE, "one step");
    }

    /// The twin of a stroke of grass dragged on the foliage plan (M6 G8): the cover's, one step.
    #[test]
    fn a_grass_stroke_dragged_on_the_foliage_plan_paints_the_terrains_cover() {
        let dir = TestDir::new("foliage_grass_stroke");
        let grove = foliage_cook::Grove::on_terrain(&dir.0);
        grove.cook();
        let mut editor = foliage_cook::editor(&grove);
        let cell = sapphire_zone::grid::CellCoord { x: -1, z: -1 };
        let before = grove.tile(cell).to_bytes();
        let stroke = r#"FoliageStroke(kind: "clump", from: (-24.0, -16.0), to: (-8.0, -16.0), radius: 4.0, density: 0)"#;
        run(&mut editor, &dir, &format!("OpenPane(Foliage), {stroke}"));
        let bytes = |editor: &Editor| {
            let tile = editor.documents().binary(foliage_cook::Grove::tile_id(cell));
            tile.expect("the terrain's tile open").bytes().to_vec()
        };
        let painted = bytes(&editor);
        assert_ne!(painted, before, "painted");
        assert_same(&text_of(&editor), foliage_cook::GROVE, "the document has no part in it");
        run(&mut editor, &dir, "Undo");
        assert_eq!(bytes(&editor), before, "one step");
        run(&mut editor, &dir, "Redo");
        assert_eq!(bytes(&editor), painted, "redone");
    }

    /// The twin of a wall stroke (M6 G10): vines hung along the grove's wall where the casts meet its steep face,
    /// one step of undo back to the document's bytes; a stroke over the flat floor meets no steep face and is
    /// refused, as is a name taken.
    #[test]
    fn a_wall_stroke_hangs_vines_on_a_steep_face_and_is_one_step_of_undo() {
        let dir = TestDir::new("foliage_wall");
        // The grove with a kind of its own for walls, `ivy`, which no rule or grass places.
        let fern = r#"(name: "fern", model: Cover("8f5a7c1e-0c3d-4e1b-a2f6-3d9e4b7c5a10")),"#;
        let ivy = r#"(name: "ivy", model: Cover("8f5a7c1e-0c3d-4e1b-a2f6-3d9e4b7c5a10")),"#;
        let grove_text = foliage_cook::GROVE.replacen(fern, &format!("{fern}\n            {ivy}"), 1);
        assert_ne!(grove_text, foliage_cook::GROVE, "the grove has its ferns' kind");
        let grove = foliage_cook::Grove::new(&dir.0);
        fs::write(&grove.foliage, &grove_text).expect("the grove with ivy");
        grove.cook();
        let mut editor = foliage_cook::editor(&grove);
        run(&mut editor, &dir, "OpenPane(Foliage)");
        let ferns = r#"FoliageWall(name: "ivy", kind: "fern", from: (6.0, 3.5, 6.0), to: (6.0, 3.5, 10.0),
            toward: (1.0, 0.0, 0.0), spacing: 1.0)"#;
        let why = refused(&mut editor, ferns);
        assert!(why.contains("`fern` is placed by \"ferns\""), "a kind a rule places isn't a wall's: {why}");
        let wall = r#"FoliageWall(name: "ivy", kind: "ivy", from: (6.0, 3.5, 6.0), to: (6.0, 3.5, 10.0),
            toward: (1.0, 0.0, 0.0), spacing: 1.0)"#;
        run(&mut editor, &dir, wall);
        let hung = text_of(&editor);
        let document = sapphire_zone::FoliageDocument::from_ron(&hung).expect("it reads");
        let [stroke] = document.walls.as_slice() else { panic!("one wall stroke: {hung}") };
        assert_eq!((stroke.name.as_str(), stroke.kind.as_str(), stroke.vines.len()), ("ivy", "ivy", 5));
        for vine in &stroke.vines {
            let [x, y, _] = vine.position;
            assert!(
                (x - foliage_cook::WALL_FACE).abs() < 1e-3 && (y - 3.5).abs() < 1e-3,
                "on the face: {vine:?}"
            );
        }
        let why = refused(&mut editor, wall);
        assert!(why.contains("called \"ivy\" already"), "{why}");
        let floor = r#"FoliageWall(name: "floor", kind: "ivy", from: (-6.0, 1.0, -6.0), to: (-6.0, 1.0, 6.0),
            toward: (0.0, -1.0, 0.0), spacing: 1.0)"#;
        let why = refused(&mut editor, floor);
        assert!(why.contains("met no face 60°"), "{why}");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), &grove_text, "one step, back to the document's bytes");
        run(&mut editor, &dir, "Redo");
        assert_same(&text_of(&editor), &hung, "redone");
        // A rule can't take a wall stroke's name.
        let why = refused(&mut editor, r#"AddFoliageRule(name: "ivy", kind: "oak")"#);
        assert!(why.contains("wall stroke is called \"ivy\" already"), "{why}");
    }

    /// The twin of a tile no stroke names on the foliage pane (M6 G7's leftovers): a stroke into a tile the
    /// document names, then the tile's entry taken out, leaves the tile the document's while its strokes are
    /// unsaved. The pane names it, the title says unsaved, undo and redo take its stroke with the document's
    /// steps, Save and push (Cmd+S) writes it, and closing asks about it and Close without saving closes it.
    #[test]
    fn a_tile_no_stroke_names_shows_on_the_foliage_pane_until_saved() {
        const OAKS: &str =
            r#"FoliageStroke(kind: "oak", from: (8.0, 16.0), to: (24.0, 16.0), radius: 4.0, density: 0)"#;
        const FERNS: &str =
            r#"FoliageStroke(kind: "fern", from: (10.0, 10.0), to: (20.0, 10.0), radius: 3.0, density: 0)"#;
        const TAKE_OUT: &str = r#"RemoveEntry("strokes[0]")"#;
        let dir = TestDir::new("foliage_kept");
        let (mut editor, grove) = on_the_grove(&dir, true);
        run(&mut editor, &dir, &format!("{OAKS}, SaveAll"));
        let named = text_of(&editor);
        let (_, tile) = foliage_cook::tiles_of(&named)[0];
        let file = editor.documents().path(tile).expect("a file").to_owned();
        let bytes = |editor: &Editor| editor.documents().binary(tile).expect("open").bytes().to_vec();
        let oaks = bytes(&editor);
        run(&mut editor, &dir, &format!("{FERNS}, {TAKE_OUT}"));
        let (taken_out, ferns) = (text_of(&editor), bytes(&editor));
        assert!(foliage_cook::tiles_of(&taken_out).is_empty(), "no stroke names the tile");
        assert_eq!(editor.foliage_kept(), [tile], "the pane names it");
        assert!(editor.unsaved(), "the title's `*`");

        // One history with the document still: the entry's removal back, then the stroke, and both again.
        run(&mut editor, &dir, "Undo, Undo");
        assert_same(&text_of(&editor), &named, "named again");
        assert_eq!(bytes(&editor), oaks, "the stroke undone");
        run(&mut editor, &dir, "Redo, Redo");
        assert_same(&text_of(&editor), &taken_out, "taken out again");
        assert_eq!(bytes(&editor), ferns, "the stroke redone");

        // Save and push writes it, and lets it go: nothing unsaved, nothing on the pane.
        run(&mut editor, &dir, "SaveAndPush");
        assert_eq!(fs::read(&file).expect("there"), ferns, "written with its document");
        assert_same(&fs::read_to_string(&grove.foliage).expect("there"), &taken_out, "and the document");
        assert!(editor.foliage_kept().is_empty(), "saved, let go");
        assert!(!editor.unsaved());

        // Named again, stroked and taken out unsaved: Close asks, and Close without saving closes the tile with the
        // document, its stroke lost and its file as saved.
        let back =
            r#"FoliageStroke(kind: "fern", from: (12.0, 10.0), to: (12.0, 10.0), radius: 2.0, density: 255)"#;
        run(&mut editor, &dir, &format!("Undo, {back}, {TAKE_OUT}, Close"));
        assert_eq!(editor.foliage_kept(), [tile]);
        assert!(editor.documents().binary(tile).is_some(), "asked, not closed");
        run(&mut editor, &dir, "CloseWithoutSaving");
        assert!(editor.current().is_none(), "the document closed");
        assert!(editor.documents().binary(tile).is_none(), "the tile with it");
        assert_eq!(fs::read(&file).expect("there"), ferns, "as saved");
    }
}

/// The look pane (M6 T15a): a day's and a light rig library's edits, each one step of undo, a partial day's, and
/// how the stage shows them, in commands, with no window. The viewport's GPU tests hold the stage to a capture.
mod look {
    use sapphire_editor::look::{LookShot, Side};
    use sapphire_render::quality::TierId;
    use sapphire_tod::light_rig::LightRigId;

    use super::*;

    fn look(editor: &mut Editor) -> TownLook {
        TownLook::clone(&editor.viewport_frame().look.expect("the look-dev stage").look)
    }

    /// The look the stage is handed, shared.
    fn shared(editor: &mut Editor) -> std::sync::Arc<TownLook> {
        editor.viewport_frame().look.expect("the look-dev stage").look
    }

    /// The pane reads its document again only when what it's read from changes: the text, for B, or the file's
    /// bytes, for A. Frames between hand the stage the look it has, not a new one to compare.
    #[test]
    fn the_stage_is_handed_the_look_it_has_until_its_document_changes() {
        let dir = TestDir::new("look_read_once");
        let path = dir.write("l/town_day.ron", LOOKDEV_DAY);
        let mut editor = editor(&dir, Some(&path));
        let first = shared(&mut editor);
        assert!(std::sync::Arc::ptr_eq(&first, &shared(&mut editor)), "read once");
        run(&mut editor, &dir, "LookHour(18.5)");
        assert!(std::sync::Arc::ptr_eq(&first, &shared(&mut editor)), "an hour reads nothing");
        run(&mut editor, &dir, r#"SetProperty(path: "keys[4].exposure?", value: "0.4")"#);
        let edited = shared(&mut editor);
        assert!(!std::sync::Arc::ptr_eq(&first, &edited), "an edit reads again");
        assert!(std::sync::Arc::ptr_eq(&edited, &shared(&mut editor)), "and once");
        run(&mut editor, &dir, "Compare(Saved)");
        let saved = shared(&mut editor);
        assert_eq!(*saved, *first, "A is as saved");
        assert!(std::sync::Arc::ptr_eq(&saved, &shared(&mut editor)), "and read once");
    }

    /// A side that doesn't read leaves the look-dev stage up, on the last look that read or the town's own, and says
    /// why, so the viewport doesn't stand the fight stage under the pane and stand the look-dev stage from cold after.
    #[test]
    fn a_day_that_doesnt_read_leaves_the_stage_up_and_says_why() {
        let dir = TestDir::new("look_unread");
        let path = dir.write("l/town_day.ron", "(not a day");
        let mut editor = editor(&dir, Some(&path));
        let shown = editor.viewport_frame().look.expect("the look-dev stage stays up");
        assert_eq!(*shown.look, TownLook::default(), "the town's own, as nothing has read");
        assert!(
            shown.note.as_deref().is_some_and(|note| note.starts_with("B doesn't read")),
            "{:?}",
            shown.note
        );
        run(&mut editor, &dir, "Compare(Saved)");
        let shown = editor.viewport_frame().look.expect("the look-dev stage stays up");
        assert!(
            shown.note.as_deref().is_some_and(|note| note.starts_with("A doesn't read")),
            "{:?}",
            shown.note
        );
    }

    #[test]
    fn a_days_key_drag_and_value_edit_are_each_one_step_saved_to_its_file() {
        let dir = TestDir::new("look_day");
        let path = dir.write("l/town_day.ron", LOOKDEV_DAY);
        let mut editor = editor(&dir, Some(&path));
        assert_eq!(look(&mut editor).day, TownLook::default().day, "the look-dev day, as the file has it");
        run(
            &mut editor,
            &dir,
            r#"Begin("move a key of the day"), SetProperty(path: "keys[4].time", value: "12.0"),
            SetProperty(path: "keys[4].time", value: "12.5"), End, Save"#,
        );
        assert!(file(&path).contains("time: 12.5,"), "saved where it was dragged");
        run(
            &mut editor,
            &dir,
            r#"Begin("edit a key's exposure"), SetProperty(path: "keys[4].exposure?", value: "0.4"), End"#,
        );
        let day = look(&mut editor).day;
        assert_eq!((day.keys()[4].time, day.keys()[4].exposure), (12.5, Some(0.4)));
        assert_eq!(day.evaluate(12.5).exposure, 0.4, "the hour is the day's own evaluation");
        run(&mut editor, &dir, "Undo");
        assert_eq!(look(&mut editor).day.keys()[4].exposure, Some(-0.2), "one undo takes the value back");
        run(&mut editor, &dir, "Undo, Save");
        assert_same(&file(&path), LOOKDEV_DAY, "and one the drag");
    }

    #[test]
    fn a_light_rigs_key_light_turn_and_value_edit_are_each_one_step() {
        let dir = TestDir::new("look_rigs");
        let path = dir.write("l/town_rigs.ron", LOOKDEV_RIGS);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            r#"Begin("turn a rig's key light"),
            SetProperty(path: "rigs[1].rig.key.camera_direction.azimuth", value: "-20.0"),
            SetProperty(path: "rigs[1].rig.key.camera_direction.elevation", value: "40.0"), End,
            Begin("edit a rig's rim"), SetProperty(path: "rigs[1].rig.rim", value: "0.6"), End, Save"#,
        );
        let rigs = look(&mut editor).rigs;
        let portrait = rigs.rig(LightRigId(1));
        let turned = portrait.key.camera_direction;
        assert_eq!((turned.azimuth, turned.elevation, portrait.rim), (-20.0, 40.0, 0.6));
        assert_eq!(look(&mut editor).day, TownLook::default().day, "a library runs on the look-dev day");
        run(&mut editor, &dir, "Undo");
        assert_eq!(look(&mut editor).rigs.rig(LightRigId(1)).rim, 0.8, "one undo the value");
        run(&mut editor, &dir, "Undo, Save");
        assert_same(&file(&path), LOOKDEV_RIGS, "one the turn");
    }

    #[test]
    fn a_partial_days_key_lies_over_the_look_dev_day() {
        let dir = TestDir::new("look_partial");
        let path = dir.write("l/cave_day.ron", CAVE_DAY);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            r#"Begin("edit a key's exposure"), SetProperty(path: "keys[0].exposure?", value: "1.5"), End"#,
        );
        let shown = look(&mut editor);
        let over = shown.over.expect("a partial day lies over the town's");
        assert_eq!(over.keys()[0].exposure, Some(1.5));
        assert_eq!(shown.day, TownLook::default().day, "over the look-dev day");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), CAVE_DAY, "one step");
    }

    #[test]
    fn the_hour_the_tier_the_shot_and_a_b_are_the_panes_own() {
        let dir = TestDir::new("look_view");
        let path = dir.write("l/town_day.ron", LOOKDEV_DAY);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, "LookHour(18.5), LookTier(MobileLow), LookShot(Wide)");
        let view = editor.look_view();
        assert_eq!((view.hour, view.tier, view.shot), (18.5, TierId::MobileLow, LookShot::Wide));
        assert!(refused(&mut editor, "LookHour(24.0)").contains("below 24"));
        assert_eq!(editor.look_view().hour, 18.5, "a refused hour keeps the one it had");
        run(&mut editor, &dir, r#"SetProperty(path: "keys[4].exposure?", value: "0.4")"#);
        run(&mut editor, &dir, "Compare(Saved)");
        let frame = editor.viewport_frame().look.expect("the stage");
        assert_eq!(
            (frame.view.side, frame.look.day.keys()[4].exposure),
            (Side::Saved, Some(-0.2)),
            "A: as saved"
        );
        run(&mut editor, &dir, "Compare(Edited)");
        assert_eq!(look(&mut editor).day.keys()[4].exposure, Some(0.4), "B: as edited");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), LOOKDEV_DAY, "showing edits nothing");
    }
}

/// The slice with its first cue at `at`, for the panes' twins.
fn ui_cue_at(at: u32) -> String {
    SLICE.replacen("(name: \"swing_windup\", at: 0)", &format!("(name: \"swing_windup\", at: {at})"), 1)
}

mod docking {
    use super::*;

    fn titles(editor: &Editor) -> usize {
        Pane::ALL.into_iter().filter(|pane| editor.shell().is_open(*pane)).count()
    }

    #[test]
    fn every_pane_is_open_with_a_tab_and_those_showing_draw() {
        let dir = TestDir::new("all");
        let mut editor = editor(&dir, None);
        run(&mut editor, &dir, "");
        assert_eq!(titles(&editor), Pane::ALL.len());
        draw(&mut editor);
    }

    #[test]
    fn a_tab_switches_what_shows() {
        let dir = TestDir::new("tab");
        let mut editor = editor(&dir, None);
        run(&mut editor, &dir, "OpenPane(Properties)");
        assert_eq!(titles(&editor), Pane::ALL.len(), "opening what's open shows it");
    }

    #[test]
    fn a_pane_splits_by_call_and_the_tree_draws_it() {
        let dir = TestDir::new("split");
        let mut editor = editor(&dir, None);
        let before = editor.shell().tree.clone();
        run(&mut editor, &dir, "Split(pane: Device, of: Preview, direction: Vertical)");
        assert_eq!(titles(&editor), Pane::ALL.len(), "it moved");
        assert_ne!(editor.shell().tree, before);
        draw(&mut editor);
    }

    /// Graph closed, a graph opened puts it beside the timeline's tabs, the two halves of one split.
    #[test]
    fn a_pane_the_layout_lacks_opens_beside_the_tile_asked_for() {
        let dir = TestDir::new("beside");
        let path = dir.write("pair.animgraph.ron", include_str!("graphs/pair.animgraph.ron"));
        let mut editor = editor(&dir, None);
        run(&mut editor, &dir, "ClosePane(Graph)");
        assert!(!editor.shell().is_open(Pane::Graph));
        run(&mut editor, &dir, &format!("Open({:?})", path.display().to_string()));
        let tiles = &editor.shell().tree.tiles;
        let graph = editor.shell().find(Pane::Graph).expect("open again");
        let timeline = editor.shell().find(Pane::Timeline).expect("open");
        let tabs = tiles.parent_of(timeline).expect("the timeline's tabs");
        let split = tiles.parent_of(graph).expect("a split");
        assert_eq!(tiles.parent_of(tabs), Some(split), "beside the timeline's tabs, in one split");
        draw(&mut editor);
    }

    #[test]
    fn a_pane_closes_by_its_tabs_close_button_and_comes_back() {
        let dir = TestDir::new("close");
        let mut editor = editor(&dir, None);
        run(&mut editor, &dir, "ClosePane(Device)");
        assert!(!editor.shell().is_open(Pane::Device));
        assert_eq!(titles(&editor), Pane::ALL.len() - 1);
        run(&mut editor, &dir, "OpenPane(Device), OpenPane(Cvars)");
        assert_eq!(titles(&editor), Pane::ALL.len());
    }

    #[test]
    fn closing_everything_leaves_a_way_back() {
        let dir = TestDir::new("everything");
        let mut editor = editor(&dir, None);
        let all: String = Pane::ALL.iter().map(|pane| format!("ClosePane({pane:?}),")).collect();
        run(&mut editor, &dir, &all);
        assert_eq!(titles(&editor), 0);
        draw(&mut editor);
        run(&mut editor, &dir, "OpenPane(Timeline)");
        assert!(editor.shell().is_open(Pane::Timeline));
        draw(&mut editor);
    }

    #[test]
    fn a_tab_dragged_to_a_panes_edge_splits_it() {
        let dir = TestDir::new("dragged");
        let mut editor = editor(&dir, None);
        run(&mut editor, &dir, "Split(pane: Cvars, of: Preview, direction: Vertical)");
        draw(&mut editor);
        let shell = editor.shell();
        let mut tile = shell.find(Pane::Cvars).expect("still there");
        let split = loop {
            tile = shell.tree.tiles.parent_of(tile).expect("in a split");
            if let Some(egui_tiles::Container::Linear(linear)) = shell.tree.tiles.get_container(tile) {
                break linear;
            }
        };
        assert_eq!(split.dir, egui_tiles::LinearDir::Vertical, "{:#?}", shell.tree);
        assert!(split.children.iter().any(|child| Some(*child) == shell.find(Pane::Preview)
            || shell.tree.tiles.parent_of(shell.find(Pane::Preview).expect("open")) == Some(*child)));
    }

    #[test]
    fn a_layout_goes_to_ron_and_back_the_same() {
        let dir = TestDir::new("ron");
        let mut editor = editor(&dir, None);
        run(&mut editor, &dir, "Split(pane: Device, of: Preview, direction: Vertical), ClosePane(Cvars)");
        let saved = editor.shell().save_layout().expect("saves");
        let mut restored = self::editor(&dir, None);
        restored.shell_mut().restore_layout(&saved).expect("restores");
        assert_eq!(restored.shell().tree, editor.shell().tree, "the same tree");
    }

    #[test]
    fn a_layout_that_doesnt_read_leaves_the_one_there() {
        let dir = TestDir::new("unread");
        let mut editor = editor(&dir, None);
        run(&mut editor, &dir, "ClosePane(Cvars)");
        let tree = editor.shell().tree.clone();
        assert!(editor.shell_mut().restore_layout("(not a layout").is_err());
        assert_eq!(editor.shell().tree, tree);
    }

    /// A script that doesn't read is refused before any of it runs, as a layout is.
    #[test]
    fn malformed_layout_graphs_are_refused_before_traversal() {
        let dir = TestDir::new("malformed");
        let mut editor = editor(&dir, None);
        let tree = editor.shell().tree.clone();
        for bad in [
            "(version: 1, commands: [ClosePane(Device), ClosePane(Nowhere)])",
            "(version: 1, commands: [ClosePane(Device)], also: 1)",
            "(version: 2, commands: [ClosePane(Device)])",
            "(commands: [ClosePane(Device)])",
        ] {
            assert!(Script::parse(bad).is_err(), "{bad}");
        }
        let path =
            dir.write(&format!("bad{SCRIPT_SUFFIX}"), "(version: 1, commands: [ClosePane(Device), Explode])");
        assert!(Script::read(&path).is_err());
        assert_eq!(editor.shell().tree, tree);
        run(&mut editor, &dir, "");
        assert_eq!(editor.shell().tree, tree);
    }

    #[test]
    fn the_editors_layout_lasts_past_the_editor() {
        let dir = TestDir::new("lasts");
        let file = dir.0.join("layout.ron");
        let mut editor = editor(&dir, None);
        editor.keep_layout_at(file.clone());
        draw(&mut editor);
        editor.poll(100.0);
        assert!(!file.exists(), "nothing's changed, so nothing's written");
        run(&mut editor, &dir, "ClosePane(Device)");
        editor.poll(200.0);
        assert!(file.exists(), "kept");
        drop(editor);

        let mut editor = self::editor(&dir, None);
        editor.keep_layout_at(file.clone());
        assert!(!editor.shell().is_open(Pane::Device));
        draw(&mut editor);
        run(&mut editor, &dir, "OpenPane(Device), ClosePane(Browser), Quit");
        assert!(editor.shell().is_open(Pane::Device));
        assert!(editor.may_quit());
        drop(editor);
        let mut next = self::editor(&dir, None);
        next.keep_layout_at(file);
        assert!(!next.shell().is_open(Pane::Browser));
    }

    #[test]
    fn a_kept_layout_that_doesnt_read_says_so_and_starts_from_the_usual() {
        let dir = TestDir::new("bad");
        let file = dir.write("layout.ron", "(not a layout");
        let mut editor = editor(&dir, None);
        editor.keep_layout_at(file.clone());
        run(&mut editor, &dir, "");
        editor.poll(100.0);
        assert!(editor.notice().is_some_and(|notice| notice.text.contains("layout.ron")));
        assert_eq!(titles(&editor), Pane::ALL.len());
        assert_eq!(fs::read_to_string(&file).expect("still there"), "(not a layout");
    }

    #[test]
    fn a_failed_layout_write_is_retried_without_another_layout_change() {
        let dir = TestDir::new("retry");
        let file = dir.0.join("layout.ron");
        let mut editor = editor(&dir, None);
        editor.keep_layout_at(file.clone());
        draw(&mut editor);
        fs::create_dir(&file).expect("a directory blocks replacement");
        run(&mut editor, &dir, "ClosePane(Device)");
        editor.poll(100.0);
        assert!(file.is_dir(), "the failure leaves the destination alone");
        fs::remove_dir(&file).expect("remove the transient obstacle");
        editor.poll(200.0);
        let saved = fs::read_to_string(&file).expect("the unchanged layout was retried");
        let mut shell = sapphire_editor::shell::Shell::new();
        shell.restore_layout(&saved).expect("reads");
        assert!(!shell.is_open(Pane::Device));
    }

    #[test]
    fn a_layout_kept_without_the_audio_pane_opens_and_the_panes_menu_brings_it_back() {
        let dir = TestDir::new("no_audio");
        let mut before = sapphire_editor::shell::Shell::new();
        before.close(Pane::Audio);
        let file = dir.write("layout.ron", &before.save_layout().expect("written"));
        let mut editor = editor(&dir, None);
        editor.keep_layout_at(file);
        assert!(editor.notice().is_none(), "{:?}", editor.notice());
        assert!(!editor.shell().is_open(Pane::Audio));
        assert_eq!(titles(&editor), Pane::ALL.len() - 1);
        run(&mut editor, &dir, "OpenPane(Audio)");
        assert!(editor.shell().is_open(Pane::Audio));
        draw(&mut editor);
    }
}

/// What a person does in a window, kept by `--record` while kittest input drives the editor, and replayed by the
/// binary's `--run`: the same bytes saved, and the same frame drawn.
mod recorded {
    use super::zone_ids::POSTS;
    use super::*;

    fn focused_field<'a>(harness: &'a Harness<'static, Editor>) -> egui_kittest::Node<'a> {
        harness
            .get_all(By::new().role(Role::TextInput))
            .find(|field| field.is_focused())
            .expect("a field has the keyboard")
    }

    /// Opens the palette, types `text` and presses Enter.
    fn palette(harness: &mut Harness<'static, Editor>, text: &str) {
        harness.key_press_modifiers(Modifiers::COMMAND, Key::P);
        harness.run_steps(2);
        assert!(harness.state().palette_is_open());
        focused_field(harness).type_text(text);
        harness.run_steps(2);
        harness.key_press(Key::Enter);
        harness.run_steps(3);
    }

    fn drag(harness: &mut Harness<'static, Editor>, from: Pos2, to: Pos2) {
        harness.hover_at(from);
        harness.run_steps(2);
        harness.drag_at(from);
        harness.step();
        for part in 1..=4 {
            harness.hover_at(from.lerp(to, part as f32 / 4.0));
            harness.step();
        }
        harness.drop_at(to);
        harness.run_steps(3);
    }

    /// Every command a session kept, run on a second editor over documents of the same names in `again`.
    fn replayed(session: &Editor, again: &TestDir) -> Editor {
        let script = session.recorded().expect("recording").clone();
        let kept = again.0.join(format!("session{SCRIPT_SUFFIX}"));
        let from = session.current().expect("a document").path().parent().expect("its folder").to_owned();
        fs::write(&kept, script.relative_to(&from.join(kept.file_name().expect("a name"))).to_text())
            .expect("the recording");
        let mut editor = editor(again, None);
        editor.run_script(&Script::read(&kept).expect("it reads")).unwrap_or_else(|error| panic!("{error}"));
        editor
    }

    /// A refused command isn't recorded, so it can't leave the session on another document unsaid: an edit after it
    /// would be of one document here and of another when played back.
    #[test]
    fn a_refused_command_leaves_a_recording_on_the_sessions_document() {
        let (session, again) = (TestDir::new("refused_current"), TestDir::new("refused_current_again"));
        for dir in [&session, &again] {
            dir.write("slice.moves.ron", SLICE);
            dir.write("a_day.ron", LOOKDEV_DAY);
        }
        let mut live = editor(&session, Some(&session.0.join("slice.moves.ron")));
        live.run(Command::Open(session.0.join("a_day.ron"))).expect("a day");
        live.record_to(session.0.join(format!("session{SCRIPT_SUFFIX}")));

        // An entry the timeline hasn't got: the day is still what's edited and saved.
        refused(&mut live, "SetInstant(entry: (mv: 0, track: Cues, index: 99), at: 3)");
        assert_eq!(live.current().expect("a document").file_name(), "a_day.ron");
        // A field the moves haven't got: the row that names it goes to them all the same, and the recording says so.
        let gone =
            Field { document: session.0.join("slice.moves.ron"), path: "moves[0].no_such_field".to_owned() };
        live.run(Command::SelectField(gone)).expect_err("no such field");
        assert_eq!(live.current().expect("a document").file_name(), "slice.moves.ron");
        run(&mut live, &session, r#"SetProperty(path: "moves[0].startup", value: "6")"#);

        let replay = replayed(&live, &again);
        assert_eq!(replay.current().expect("a document").file_name(), "slice.moves.ron");
        assert_same(&text_of(&replay), &text_of(&live), "the edit, on the same document");
    }

    /// Going to moves that aren't the ones on the timeline is kept as opening them, which puts them on it, so a
    /// refusal that went there has done that too: what the timeline edits next is of the same moves in both.
    #[test]
    fn a_refused_field_of_other_moves_puts_them_on_the_timeline_as_its_recording_does() {
        let (session, again) = (TestDir::new("refused_moves"), TestDir::new("refused_moves_again"));
        for dir in [&session, &again] {
            dir.write("one.moves.ron", SLICE);
            dir.write("two.moves.ron", SLICE);
        }
        let mut live = editor(&session, Some(&session.0.join("one.moves.ron")));
        live.run(Command::Open(session.0.join("two.moves.ron"))).expect("the other moves");
        live.record_to(session.0.join(format!("session{SCRIPT_SUFFIX}")));
        let gone =
            Field { document: session.0.join("one.moves.ron"), path: "moves[0].no_such_field".to_owned() };
        live.run(Command::SelectField(gone)).expect_err("no such field");
        run(&mut live, &session, &format!("SetInstant(entry: {FIRST_CUE}, at: 3)"));

        let mut replay = replayed(&live, &again);
        for name in ["one.moves.ron", "two.moves.ron"] {
            live.run(Command::Open(session.0.join(name))).expect("open");
            replay.run(Command::Open(again.0.join(name))).expect("open");
            assert_same(&text_of(&replay), &text_of(&live), name);
        }
    }

    /// The commands that select the first placement of each of two zones, written to `dir`, the first one current.
    fn two_zones(dir: &TestDir) -> String {
        let pick = |name: &str| format!(r#"(document: "{name}", path: "placements[0]")"#);
        dir.write("one.zone.ron", POSTS);
        dir.write("two.zone.ron", POSTS);
        format!(
            r#"Open("two.zone.ron"), Open("one.zone.ron"), SelectObjects([{}, {}])"#,
            pick("one.zone.ron"),
            pick("two.zone.ron")
        )
    }

    /// An edit of what's selected is the current document's edit, though another document was opened since: an undo
    /// right after it takes it back.
    #[test]
    fn a_shared_edit_goes_to_a_document_it_edited() {
        let dir = TestDir::new("shared_elsewhere");
        let select = two_zones(&dir);
        dir.write("slice.moves.ron", SLICE);
        let mut editor = editor(&dir, None);
        run(&mut editor, &dir, &format!(r#"{select}, Open("slice.moves.ron")"#));
        run(&mut editor, &dir, r#"SetShared(path: "at[1]", value: "9.0")"#);
        assert!(text_of(&editor).contains("(-6.0, 9.0, -6.0)"), "one of the zones is current");
        run(&mut editor, &dir, "Undo");
        for name in ["one.zone.ron", "two.zone.ron"] {
            run(&mut editor, &dir, &format!(r#"Open("{name}")"#));
            assert_same(&text_of(&editor), POSTS, name);
        }
    }

    /// A zone's layer has its undo with its zone, which stays the current one when an object of the layer's is edited.
    #[test]
    fn a_shared_edit_in_a_layer_leaves_its_zone_current() {
        let dir = TestDir::new("shared_layer");
        let layer = r#"(
    type: "sapphire::zone::ZoneLayer",
    version: 1,
    data: (
        placements: [(id: "gate", prefab: "1ff3290e-5fa9-4f61-b891-2ca6d76b285f", at: (6.0, 0.0, 0.0))],
    ),
)
"#;
        dir.write("dress.zonelayer.ron", layer);
        let grid = "        grid: (cell_size: 16.0),\n";
        let zone = POSTS.replacen(grid, &format!("{grid}        layers: [\"./dress.zonelayer.ron\"],\n"), 1);
        let path = dir.write("posts.zone.ron", &zone);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            r#"SelectObjects([(document: "dress.zonelayer.ron", path: "placements[0]")]),
            SetShared(path: "at[1]", value: "9.0")"#,
        );
        assert_eq!(editor.current().expect("a document").file_name(), "posts.zone.ron");
        run(&mut editor, &dir, "Undo, SaveAll");
        assert_same(&file(&dir.0.join("dress.zonelayer.ron")), layer, "taken back from the zone");
    }

    /// A step of two documents undone in one, the other closed since, is said and is done: a script goes on past it,
    /// and a recording has it.
    #[test]
    fn a_step_undone_in_one_document_alone_is_recorded() {
        let (session, again) = (TestDir::new("alone"), TestDir::new("alone_again"));
        let select = two_zones(&session);
        two_zones(&again);
        let mut live = editor(&session, None);
        live.record_to(session.0.join(format!("session{SCRIPT_SUFFIX}")));
        run(
            &mut live,
            &session,
            &format!(
                r#"{select}, SetShared(path: "at[1]", value: "9.0"), SaveAll, Open("two.zone.ron"), Close,
                Open("one.zone.ron"), Undo"#
            ),
        );
        assert_same(&text_of(&live), POSTS, "undone here");
        let said = live.notice().expect("it says what it left").text.clone();
        assert!(said.contains("two.zone.ron"), "{said}");
        let replay = replayed(&live, &again);
        assert_same(&text_of(&replay), POSTS, "and in the replay");
    }

    #[test]
    fn a_recorded_session_replays_to_the_same_bytes_and_frame() {
        let session = TestDir::new("session");
        let path = session.write("player.moves.ron", PLAYER);
        let script = session.0.join(format!("session{SCRIPT_SUFFIX}"));
        let mut editor = editor(&session, Some(&path));
        editor.record_to(script.clone());
        let mut harness = Harness::builder()
            .with_size((1400.0, 900.0))
            .with_accessibility_check(false)
            .build_ui_state(|ui, editor: &mut Editor| editor.ui(ui), editor);
        harness.run_steps(3);

        // A drag of a window's end, two ticks on.
        let start = harness.get_by_label("hit volumes light_1_hit 7..11 start").rect().center();
        let end = harness.get_by_label("hit volumes light_1_hit 7..11 end").rect().center();
        let per_tick = (end.x - start.x + 2.0) / 4.0;
        drag(&mut harness, end, end + egui::vec2(2.0 * per_tick, 0.0));
        // Taken back by the palette, and brought back by the keys.
        palette(&mut harness, "Undo");
        assert_same(harness.state().current().expect("a file").text(), PLAYER, "undone");
        harness.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
        harness.run_steps(2);
        // A cue renamed in the inspector.
        harness.get_by_label("cues swing at 7").click();
        harness.run_steps(3);
        harness.get(By::new().role(Role::TextInput).value("\"swing\"")).focus();
        harness.run_steps(1);
        harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
        harness.run_steps(1);
        focused_field(&harness).type_text("\"swung\"");
        harness.run_steps(2);
        harness.key_press(Key::Enter);
        harness.run_steps(3);
        // The device pane closed by its tab's button: what it says of a link changes by the clock.
        let tab = harness.get_by_label("Device").rect();
        let close = Pos2::new(tab.right() - 14.0, tab.center().y);
        harness.hover_at(close);
        harness.run_steps(2);
        harness.drag_at(close);
        harness.run_steps(1);
        harness.drop_at(close);
        harness.run_steps(3);
        // The playhead by a key, and a save by the palette.
        harness.key_press(Key::Home);
        harness.run_steps(2);
        palette(&mut harness, "Save");
        assert!(!harness.state().palette_is_open());

        let edited = hand_edit(PLAYER, "light_1", "to: 11,", "to: 13,").replacen(
            "(name: \"swing\", at: 7)",
            "(name: \"swung\", at: 7)",
            1,
        );
        assert_same(&file(&path), &edited, "saved");
        let recorded = harness.state().recorded().expect("recording").clone();
        let names: Vec<_> = recorded.commands.iter().map(Command::name).collect();
        for name in
            ["Open", "Begin", "SetWindow", "End", "Undo", "Redo", "SetValue", "ClosePane", "Tick", "Save"]
        {
            assert!(names.contains(&name), "{name} in {names:?}");
        }
        let frame = session.0.join("session.png");
        sapphire_editor::cli::write_frame(harness.state_mut(), 1000, 700, &frame).expect("drawn");
        drop(harness);
        let kept = Script::read(&script).expect("the recording reads");
        assert_eq!(kept.commands.len(), recorded.commands.len(), "the file has every command");

        // Played back on the documents as they were, by the binary.
        let replay = TestDir::new("replay");
        replay.write("player.moves.ron", PLAYER);
        fs::copy(path.with_extension("ron.meta"), replay.0.join("player.moves.ron.meta"))
            .expect("its sidecar");
        fs::copy(&script, replay.0.join(format!("session{SCRIPT_SUFFIX}"))).expect("the recording");
        let output = Process::new(env!("CARGO_BIN_EXE_sapphire_editor"))
            .args(["player.moves.ron", "--run", &format!("session{SCRIPT_SUFFIX}"), "--capture"])
            .arg(session.0.join("replay.png"))
            .args(["--size", "1000x700", "--link", "127.0.0.1:9", "--content", "no cook here"])
            .current_dir(&replay.0)
            .output()
            .expect("it runs");
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        assert_same(&file(&replay.0.join("player.moves.ron")), &edited, "the same bytes");
        let (session_frame, replayed) =
            (fs::read(&frame).expect("a PNG"), fs::read(session.0.join("replay.png")).expect("a PNG"));
        assert!(session_frame == replayed, "the same frame, to the byte");
    }

    /// A long drag, recorded, writes the file once a frame at most, not once a command (the drag runs two each
    /// frame it moves), and what the file keeps replays to the same bytes.
    #[test]
    fn a_long_recorded_drag_writes_its_file_once_a_frame_at_most() {
        let session = TestDir::new("long_drag");
        let path = session.write("player.moves.ron", PLAYER);
        let script = session.0.join(format!("session{SCRIPT_SUFFIX}"));
        let mut recording = editor(&session, Some(&path));
        recording.record_to(script.clone());
        assert_eq!(recording.recording_writes(), Some(1), "the documents open when it starts");
        let mut harness = Harness::builder()
            .with_size((1400.0, 900.0))
            .with_accessibility_check(false)
            .build_ui_state(|ui, editor: &mut Editor| editor.ui(ui), recording);
        harness.run_steps(3);
        let (writes, kept) = {
            let state = harness.state();
            (
                state.recording_writes().expect("recording"),
                state.recorded().expect("recording").commands.len(),
            )
        };

        // The window's end dragged a tick on and back, two ticks on and back, frame after frame.
        let start = harness.get_by_label("hit volumes light_1_hit 7..11 start").rect().center();
        let end = harness.get_by_label("hit volumes light_1_hit 7..11 end").rect().center();
        let per_tick = (end.x - start.x + 2.0) / 4.0;
        let mut frames = 0;
        harness.hover_at(end);
        harness.run_steps(2);
        harness.drag_at(end);
        harness.step();
        frames += 3;
        for frame in 0..120 {
            let ticks = if frame % 2 == 0 { 1.0 } else { 2.0 };
            harness.hover_at(end + egui::vec2(ticks * per_tick, 0.0));
            harness.step();
            frames += 1;
        }
        harness.drop_at(end + egui::vec2(2.0 * per_tick, 0.0));
        harness.run_steps(3);
        frames += 3;

        let state = harness.state();
        let wrote = state.recording_writes().expect("recording") - writes;
        let ran = (state.recorded().expect("recording").commands.len() - kept) as u64;
        assert!(ran >= 200, "the drag ran a command or two a frame: {ran}");
        assert!(wrote <= frames, "once a frame at most: {wrote} writes over {frames} frames");
        assert!(wrote * 3 <= ran * 2, "fewer writes than commands: {wrote} for {ran}");
        harness.state_mut().run(Command::Save).expect("saved");
        let recorded = harness.state().recorded().expect("recording").clone();
        let saved = file(&path);
        assert_ne!(saved, PLAYER, "the drag moved the window");
        drop(harness);

        let kept = Script::read(&script).expect("the recording reads");
        assert_eq!(kept.commands.len(), recorded.commands.len(), "the file has every command");
        let replay = TestDir::new("long_drag_replay");
        let replayed = replay.write("player.moves.ron", PLAYER);
        fs::copy(path.with_extension("ron.meta"), replay.0.join("player.moves.ron.meta"))
            .expect("its sidecar");
        fs::copy(&script, replay.0.join(format!("session{SCRIPT_SUFFIX}"))).expect("the recording");
        let mut editor = editor(&replay, None);
        let kept = Script::read(&replay.0.join(format!("session{SCRIPT_SUFFIX}"))).expect("reads");
        editor.run_script(&kept).expect("it replays");
        assert_same(&file(&replayed), &saved, "the same bytes");
    }

    /// The palette finds by words, fills in what a command takes, and Escape closes it with nothing run.
    #[test]
    fn the_palette_runs_what_it_finds() {
        let dir = TestDir::new("palette");
        let path = dir.write("warrior.moves.ron", WARRIOR);
        let mut harness = Harness::builder()
            .with_size((1400.0, 900.0))
            .with_accessibility_check(false)
            .build_ui_state(|ui, editor: &mut Editor| editor.ui(ui), editor(&dir, Some(&path)));
        harness.run_steps(3);
        palette(&mut harness, "Tick(5)");
        assert_eq!(harness.state().tick(), 5);
        assert!(!harness.state().palette_is_open());

        // A pick that takes arguments puts its template in the field, to fill in.
        harness.key_press_modifiers(Modifiers::COMMAND, Key::P);
        harness.run_steps(2);
        focused_field(&harness).type_text("select move");
        harness.run_steps(2);
        harness.get_by_label_contains("SelectMove:").click();
        harness.run_steps(3);
        assert!(harness.state().palette_is_open());
        let filled = harness.get_all(By::new().role(Role::TextInput)).any(|field| {
            field.accesskit_node().value().is_some_and(|value| value.starts_with("SelectMove("))
        });
        assert!(filled, "the template, to fill in");
        harness.key_press(Key::Escape);
        harness.run_steps(2);
        assert!(!harness.state().palette_is_open());
        harness.key_press_modifiers(Modifiers::COMMAND, Key::P);
        harness.run_steps(2);
        harness.get_by_label("Find").click();
        harness.run_steps(2);
        assert!(harness.state().palette_is_open());
        harness.key_press(Key::Escape);
        harness.run_steps(2);
        assert!(!harness.state().palette_is_open());
        assert_same(harness.state().current().expect("a file").text(), WARRIOR, "nothing ran");
    }
}

/// A zone's placements by their IDs (M6 T8a): a selection stays on what it named however its list shifts, and
/// `MigrateZone` writes a version 1 zone's IDs.
mod zone_ids {
    use sapphire_zone::ZoneDocument;

    use super::*;

    pub(super) const POSTS: &str = r#"(
    type: "sapphire::zone::ZoneDocument",
    version: 3,
    data: (
        grid: (cell_size: 16.0),
        placements: [
            (id: "3fa91c07", prefab: "1ff3290e-5fa9-4f61-b891-2ca6d76b285f", at: (-6.0, 0.0, -6.0)),
            (id: "8b2e5d40", prefab: "1ff3290e-5fa9-4f61-b891-2ca6d76b285f", at: (6.0, 0.0, -6.0)),
            (id: "c41d0a9f", prefab: "1ff3290e-5fa9-4f61-b891-2ca6d76b285f", at: (0.0, 0.0, 3.0)),
        ],
        spawners: [(name: "guard", position: (0.0, 0.0, 8.0), spawns: "warrior")],
    ),
)
"#;

    /// [`POSTS`] as someone else saved it: a placement put in first, so every other one is a place further on.
    fn with_one_first(text: &str) -> String {
        let first = r#"(id: "3fa91c07""#;
        let new = r#"(id: "0d17e6b2", prefab: "1ff3290e-5fa9-4f61-b891-2ca6d76b285f", at: (0.0, 0.0, -9.0)),
            "#;
        text.replacen(first, &format!("{new}{first}"), 1)
    }

    fn value(editor: &Editor) -> ZoneDocument {
        ZoneDocument::from_ron(&text_of(editor)).expect("a zone")
    }

    fn placed(value: &ZoneDocument, id: &str) -> [f32; 3] {
        value.placements.iter().find(|placement| placement.id == id).expect(id).at
    }

    /// An edit of the placement selected, unsaved, when someone saves the zone with one put in before it: the
    /// edit goes back on top on the same placement, and the selection is still that placement, a place further.
    #[test]
    fn a_selection_survives_a_merge_that_shifts_its_place() {
        let dir = TestDir::new("zone_ids_merge");
        let path = dir.write("y/posts.zone.ron", POSTS);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            r#"SelectPlacement(Some("8b2e5d40")), SetShared(path: "at[1]", value: "2.0")"#,
        );
        assert_eq!(editor.selected_placements(), [1]);
        fs::write(&path, with_one_first(POSTS)).expect("someone's save");
        poll_until(&mut editor, "the conflict", |editor| {
            editor.current().is_some_and(|file| file.conflict().is_some())
        });
        run(&mut editor, &dir, "MineOnTop");
        let merged = value(&editor);
        assert_eq!(merged.placements[0].id, "0d17e6b2", "theirs is in");
        assert_eq!(placed(&merged, "8b2e5d40"), [6.0, 2.0, -6.0], "mine is on the same placement");
        assert_eq!(editor.selected_placements(), [2], "the selection follows it to its new place");

        // The next edit lands on it too, and so does one after an entry before it is taken out.
        run(&mut editor, &dir, r#"SetShared(path: "at[1]", value: "3.0"), RemoveEntry("placements[0]")"#);
        assert_eq!(editor.selected_placements(), [1]);
        run(&mut editor, &dir, r#"SetShared(path: "at[0]", value: "5.0"), Save"#);
        let saved = ZoneDocument::from_ron(&file(&path)).expect("a zone");
        assert_eq!(placed(&saved, "8b2e5d40"), [5.0, 3.0, -6.0]);
        assert_eq!(placed(&saved, "3fa91c07"), [-6.0, 0.0, -6.0], "the others are as they were");
        assert_eq!(placed(&saved, "c41d0a9f"), [0.0, 0.0, 3.0]);
        assert!(refused(&mut editor, r#"SelectPlacement(Some("0d17e6b2"))"#).contains("no placement"));
    }

    /// A placement added takes an ID of its own, and a selection made before it stays where it was.
    #[test]
    fn an_added_placement_takes_a_fresh_id() {
        let dir = TestDir::new("zone_ids_add");
        let path = dir.write("y/posts.zone.ron", POSTS);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, r#"SelectPlacement(Some("c41d0a9f")), AddEntry("placements")"#);
        let added = value(&editor);
        assert_eq!(added.placements.len(), 4);
        let id = &added.placements[3].id;
        assert!(id.len() == 8 && id.chars().all(|c| c.is_ascii_hexdigit()), "{id}");
        assert!(added.placements[..3].iter().all(|placement| &placement.id != id));
        assert_eq!(editor.selected_placements(), [2]);
    }

    /// A version 1 zone refuses an edit that would shift its places' IDs until `MigrateZone` writes them, which
    /// saves the file as the migration writes it.
    #[test]
    fn migrate_zone_writes_a_version_one_zones_ids_and_saves() {
        let dir = TestDir::new("zone_ids_migrate");
        let old = POSTS
            .replace("version: 3", "version: 1")
            .replace(r#"id: "3fa91c07", "#, "")
            .replace(r#"id: "8b2e5d40", "#, "")
            .replace(r#"id: "c41d0a9f", "#, "");
        let path = dir.write("y/posts.zone.ron", &old);
        let mut editor = editor(&dir, Some(&path));
        let shifts = refused(&mut editor, r#"RemoveEntry("placements[0]")"#);
        assert!(shifts.contains("MigrateZone"), "{shifts}");
        run(&mut editor, &dir, "MigrateZone");
        let migrated = sapphire_document::zone::migrate(&old).expect("migrates").expect("at version 1");
        assert_same(&file(&path), &migrated, "saved as the migration writes it");
        assert!(migrated.contains(r#"(id: "placement-1", prefab"#), "{migrated}");
        assert!(editor.notice().is_some_and(|notice| notice.text.contains("version 3")));
        run(&mut editor, &dir, "MigrateZone");
        assert!(editor.notice().is_some_and(|notice| notice.text.contains("newest version already")));
        run(&mut editor, &dir, r#"RemoveEntry("placements[0]"), Save"#);
        let saved = ZoneDocument::from_ron(&file(&path)).expect("a zone");
        let ids: Vec<&str> = saved.placements.iter().map(|placement| placement.id.as_str()).collect();
        assert_eq!(ids, ["placement-1", "placement-2"], "the IDs stay with their placements");
    }

    /// An ID another entry has, or a `rotation` beside a `turn`, is refused by its field, the text as it was.
    #[test]
    fn a_shared_id_or_a_turn_beside_a_rotation_is_refused_by_its_field() {
        let dir = TestDir::new("zone_ids_refused");
        let path = dir.write("y/posts.zone.ron", POSTS);
        let mut editor = editor(&dir, Some(&path));
        let shared = refused(&mut editor, r#"SetProperty(path: "placements[1].id", value: "\"3fa91c07\"")"#);
        assert!(shared.contains("placements[1].id") && shared.contains("placements[0]"), "{shared}");
        run(&mut editor, &dir, r#"SetProperty(path: "placements[1].turn", value: "30.0")"#);
        let both = refused(
            &mut editor,
            r#"SetProperty(path: "placements[1].rotation", value: "Some((0.0, 30.0, 0.0))")"#,
        );
        assert!(both.contains("placements[1].rotation") && both.contains("turn"), "{both}");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), POSTS, "only the turn went in, and it came out");
    }

    /// A session that adds a placement records the ID it drew (`AddEntryAs`), so its replay makes the same entry,
    /// selects it by that ID and moves it, to the same bytes; one asked for by a taken ID is refused.
    #[test]
    fn a_recorded_add_replays_to_the_same_bytes() {
        let dir = TestDir::new("zone_ids_recorded");
        let path = dir.write("y/posts.zone.ron", POSTS);
        let script = dir.0.join(format!("session{SCRIPT_SUFFIX}"));
        let mut first = editor(&dir, Some(&path));
        first.record_to(script.clone());
        run(&mut first, &dir, r#"AddEntry("placements")"#);
        let id = value(&first).placements[3].id.clone();
        let commands =
            format!(r#"SelectPlacement(Some("{id}")), SetShared(path: "at[0]", value: "4.0"), Save"#);
        run(&mut first, &dir, &commands);
        let saved = file(&path);
        let recorded = format!("{:?}", first.recorded().expect("recording").commands);
        assert!(
            recorded.contains(&format!("AddEntryAs {{ path: \"placements\", id: \"{id}\" }}")),
            "{recorded}"
        );
        drop(first);

        fs::write(&path, POSTS).expect("the zone as it was");
        let mut replay = editor(&dir, Some(&path));
        let kept = Script::read(&script).expect("the recording reads");
        replay.run_script(&kept).unwrap_or_else(|error| panic!("{error}"));
        assert_same(&file(&path), &saved, "the replay's save");
        assert_eq!(replay.selected_placements(), [3]);
        let taken = refused(&mut replay, &format!(r#"AddEntryAs(path: "placements", id: "{id}")"#));
        assert!(taken.contains(&id) && taken.contains("already"), "{taken}");
    }

    /// A selected placement given a new ID, and a selected spawner a new name, stay selected by it, and an undo
    /// keeps them selected by the old one.
    #[test]
    fn a_renamed_entry_stays_selected() {
        let dir = TestDir::new("zone_ids_rename");
        let path = dir.write("y/posts.zone.ron", POSTS);
        let mut editor = editor(&dir, Some(&path));
        run(
            &mut editor,
            &dir,
            r#"SelectPlacement(Some("8b2e5d40")), SetShared(path: "id", value: "\"gate_post\"")"#,
        );
        assert_eq!(editor.selected_placements(), [1]);
        assert_eq!(value(&editor).placements[1].id, "gate_post");
        run(&mut editor, &dir, r#"SetShared(path: "at[1]", value: "1.0"), Undo, Undo"#);
        assert_eq!(editor.selected_placements(), [1], "back to its old ID");
        assert_same(&text_of(&editor), POSTS, "both undone");

        let spawner = |name: &str| {
            format!(r#"SelectObjects([(document: "y/posts.zone.ron", path: "spawners[\"{name}\"]")])"#)
        };
        run(&mut editor, &dir, &spawner("guard"));
        run(
            &mut editor,
            &dir,
            r#"SetShared(path: "name", value: "\"sentry\""), SetShared(path: "position[0]", value: "2.0")"#,
        );
        let zone = value(&editor);
        assert_eq!((zone.spawners[0].name.as_str(), zone.spawners[0].position[0]), ("sentry", 2.0));
        refused(&mut editor, &spawner("guard"));
    }

    /// A merge that brings in an ID the zone's unsaved entry has: the entry doesn't go back on top, naming the ID
    /// and its list, and nothing is renumbered.
    #[test]
    fn a_merge_bringing_in_a_taken_id_is_refused_by_its_field() {
        let dir = TestDir::new("zone_ids_taken");
        let path = dir.write("y/posts.zone.ron", POSTS);
        let mut editor = editor(&dir, Some(&path));
        run(&mut editor, &dir, r#"AddEntryAs(path: "placements", id: "0d17e6b2")"#);
        fs::write(&path, with_one_first(POSTS)).expect("someone's save, with the same ID");
        poll_until(&mut editor, "the conflict", |editor| {
            editor.current().is_some_and(|file| file.conflict().is_some())
        });
        let said = match editor.run(Command::MineOnTop) {
            Err(text) => text,
            Ok(()) => editor.notice().map(|notice| notice.text.clone()).unwrap_or_default(),
        };
        let text = text_of(&editor);
        assert!(said.contains("`0d17e6b2` in `placements`") && said.contains("didn't"), "{said}");
        assert_eq!(text.matches("0d17e6b2").count(), 1, "never renumbered, and not put in twice: {text}");
    }
}

// Every zone object drawn and picked (M6 T9a): a scripted click at each kind's projected place, and a box.
mod zone_picks {
    use std::sync::Arc;

    use sapphire_document::walk;
    use sapphire_editor::gizmo::ViewCamera;
    use sapphire_editor::markers::{ObjectKind, keyed};
    use sapphire_math::Vec3;
    use sapphire_render::CameraData;
    use sapphire_zone::ZoneDocument;

    use super::*;

    const EVERY_KIND: &str = include_str!("zones/every_kind.zone.ron");

    /// The view a test clicks in: from above and aside of everything the zone holds.
    fn view() -> (ViewCamera, egui::Rect) {
        let camera = CameraData::look_at(
            Vec3::new(11.0, 30.0, -14.0),
            Vec3::new(11.0, 0.0, 9.0),
            Vec3::Y,
            0.8,
            1.6,
            0.1,
        );
        (ViewCamera::of(&camera), egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1120.0, 700.0)))
    }

    /// The command a click at `at` in the view runs, as the viewport makes it.
    fn click_at(at: Pos2, adding: bool) -> String {
        let (camera, rect) = view();
        let ray = camera.ray(at, rect);
        let reach = camera.reach(at, rect, 16.0);
        let [x, y, z] = ray.origin.to_array();
        let [dx, dy, dz] = ray.direction.to_array();
        format!(
            "PickInZone(from: ({x:?}, {y:?}, {z:?}), toward: ({dx:?}, {dy:?}, {dz:?}), reach: {reach:?}, adding: {adding})"
        )
    }

    /// An editor on the zone with one of each kind.
    fn every_kind() -> (TestDir, Editor) {
        let dir = TestDir::new("every_kind");
        let path = dir.write("z/every_kind.zone.ron", EVERY_KIND);
        let editor = editor(&dir, Some(&path));
        (dir, editor)
    }

    /// The selection's paths.
    fn selected(editor: &Editor) -> Vec<String> {
        editor.selection().iter().map(|object| object.path.to_string()).collect()
    }

    /// A click at where `kind`'s object called `key` shows selects it alone, by a path that reads in the zone, and
    /// edits nothing.
    #[track_caller]
    fn a_click_picks(kind: ObjectKind, key: &str) {
        let (dir, mut editor) = every_kind();
        let objects = editor.zone_objects().expect("the zone reads");
        let path = keyed(kind, key);
        let object = &objects.objects[objects.find(&path).expect("an object of the kind")];
        let zone = ZoneDocument::from_ron(EVERY_KIND).expect("reads");
        assert!(walk::get(&zone, &path).is_ok(), "{path} reads in the zone");
        let (camera, rect) = view();
        let at = camera.to_screen(object.at().expect("a place"), rect).expect("in view");
        assert!(rect.contains(at), "{kind:?} shows at {at:?}");
        run(&mut editor, &dir, r#"SelectPlacement(Some("post"))"#);
        run(&mut editor, &dir, &click_at(at, false));
        assert_eq!(selected(&editor), [path.to_string()], "{kind:?}");
        assert_same(&text_of(&editor), EVERY_KIND, "picking edits nothing");
    }

    #[test]
    fn a_click_picks_a_placement() {
        a_click_picks(ObjectKind::Placement, "post");
    }

    #[test]
    fn a_click_picks_an_instance() {
        a_click_picks(ObjectKind::Instance, "crate");
    }

    #[test]
    fn a_click_picks_a_light() {
        a_click_picks(ObjectKind::Light, "lamp");
    }

    #[test]
    fn a_click_picks_a_reflection_probe() {
        a_click_picks(ObjectKind::ReflectionProbe, "hall");
    }

    #[test]
    fn a_click_picks_a_reflection_box() {
        a_click_picks(ObjectKind::ReflectionBox, "hall");
    }

    #[test]
    fn a_click_picks_a_trigger() {
        a_click_picks(ObjectKind::Trigger, "door");
    }

    #[test]
    fn a_click_picks_a_checkpoint() {
        a_click_picks(ObjectKind::Checkpoint, "start");
    }

    #[test]
    fn a_click_picks_a_spawner() {
        a_click_picks(ObjectKind::Spawner, "player_start");
    }

    #[test]
    fn a_click_picks_a_spline() {
        a_click_picks(ObjectKind::Spline, "rail");
    }

    #[test]
    fn a_click_picks_an_exit() {
        a_click_picks(ObjectKind::Exit, "door");
    }

    #[test]
    fn a_click_picks_an_atmosphere_volume() {
        a_click_picks(ObjectKind::AtmosphereVolume, "haze");
    }

    #[test]
    fn a_click_picks_a_weather_region() {
        a_click_picks(ObjectKind::WeatherRegion, "drizzle");
    }

    #[test]
    fn a_click_picks_a_wind_volume() {
        a_click_picks(ObjectKind::WindVolume, "gust");
    }

    #[test]
    fn a_click_picks_a_water_body() {
        a_click_picks(ObjectKind::WaterBody, "pond");
    }

    #[test]
    fn a_click_picks_a_water_probe() {
        a_click_picks(ObjectKind::WaterProbe, "pond");
    }

    #[test]
    fn a_click_picks_a_room() {
        a_click_picks(ObjectKind::Room, "cellar");
    }

    #[test]
    fn a_click_picks_an_ambient_post() {
        a_click_picks(ObjectKind::AmbientPost, "well");
    }

    #[test]
    fn a_click_picks_an_ambient_walk() {
        a_click_picks(ObjectKind::AmbientWalk, "lap");
    }

    #[test]
    fn a_click_picks_an_effect() {
        a_click_picks(ObjectKind::Effect, "embers");
    }

    /// A pick a script asks for with a ray or a reach that isn't a number, or a box with a corner that isn't, is
    /// refused; a reach as wide as can be picks as the widest does, and the pick ends.
    #[test]
    fn a_pick_or_a_box_that_isnt_numbers_is_refused() {
        let (dir, mut editor) = every_kind();
        refused(
            &mut editor,
            "PickInZone(from: (0.0, 30.0, 0.0), toward: (0.0, -1.0, 0.0), reach: inf, adding: false)",
        );
        refused(
            &mut editor,
            "PickInZone(from: (NaN, 30.0, 0.0), toward: (0.0, -1.0, 0.0), reach: 0.1, adding: false)",
        );
        let identity = "1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0";
        refused(
            &mut editor,
            &format!("SelectInBox(view: ({identity}), from: (NaN, 0.0), to: (1.0, 1.0), adding: false)"),
        );
        run(
            &mut editor,
            &dir,
            "PickInZone(from: (12.0, 30.0, 8.0), toward: (0.0, -1.0, 0.0), reach: 1e30, adding: false)",
        );
        assert_eq!(editor.selection().len(), 1, "the widest reach picks one");
        assert_same(&text_of(&editor), EVERY_KIND, "picking edits nothing");
    }

    /// A zone recovered in place of the one open, with an unsaved move of its spawner, is picked by the recovered
    /// text: what was made of the one it replaced is made again, though both are a document's first revision.
    #[test]
    fn a_recovered_zone_is_picked_by_its_own_text() {
        let dir = TestDir::new("every_kind_recovered");
        let path = dir.write("z/every_kind.zone.ron", EVERY_KIND);
        let journal = dir.0.join("journal");
        let keeping = |dir: &TestDir| {
            let mut editor = editor(dir, Some(&path));
            editor.keep_journal_at(&journal);
            editor
        };
        let mut first = keeping(&dir);
        run(&mut first, &dir, r#"SetProperty(path: "spawners[\"player_start\"].position[2]", value: "4.0")"#);
        drop(first);

        let mut next = keeping(&dir);
        let before = next.zone_objects().expect("reads");
        let spawner = keyed(ObjectKind::Spawner, "player_start");
        assert_eq!(
            before.objects[before.find(&spawner).expect("there")].at(),
            Some(Vec3::new(12.0, 0.0, 8.0))
        );
        run(&mut next, &dir, r#"Recover("z/every_kind.zone.ron")"#);
        let after = next.zone_objects().expect("reads");
        assert_eq!(after.objects[after.find(&spawner).expect("there")].at(), Some(Vec3::new(12.0, 0.0, 4.0)));
        let (camera, rect) = view();
        let at = camera.to_screen(Vec3::new(12.0, 0.0, 4.0), rect).expect("in view");
        run(&mut next, &dir, &click_at(at, false));
        assert_eq!(selected(&next), [spawner.to_string()], "picked where it was moved to");
    }

    /// Every kind has its test above.
    #[test]
    fn every_kind_has_a_click() {
        let here = include_str!("scripts.rs");
        for kind in ObjectKind::ALL {
            let call = format!("a_click_picks(ObjectKind::{kind:?},");
            assert!(here.contains(&call), "{kind:?} has no test of its own");
        }
    }

    /// A click on nothing selects nothing, a Cmd-click adds what it picks and takes it out again, and a picked
    /// placement takes the gizmo.
    #[test]
    fn a_click_on_nothing_selects_nothing_and_cmd_adds() {
        let (dir, mut editor) = every_kind();
        let objects = editor.zone_objects().expect("the zone reads");
        let (camera, rect) = view();
        let shown = |kind, key| {
            let object = &objects.objects[objects.find(&keyed(kind, key)).expect("there")];
            camera.to_screen(object.at().expect("a place"), rect).expect("in view")
        };
        run(&mut editor, &dir, &click_at(shown(ObjectKind::Placement, "post"), false));
        assert_eq!(editor.selected_placement(), Some(0), "the gizmo's on it");
        run(&mut editor, &dir, &click_at(shown(ObjectKind::Spawner, "player_start"), true));
        assert_eq!(selected(&editor), [r#"placements["post"]"#, r#"spawners["player_start"]"#]);
        run(&mut editor, &dir, &click_at(shown(ObjectKind::Placement, "post"), true));
        assert_eq!(selected(&editor), [r#"spawners["player_start"]"#], "taken out");
        run(&mut editor, &dir, &click_at(rect.left_top() + egui::vec2(2.0, 2.0), false));
        assert!(editor.selection().is_empty());
    }

    /// A box just around where the post, the crate and the lamp show holds them and nothing else.
    #[test]
    fn a_box_selects_exactly_what_it_holds() {
        let (dir, mut editor) = every_kind();
        let (camera, rect) = view();
        let shown: Vec<Pos2> = [Vec3::ZERO, Vec3::new(6.0, 0.0, 0.0), Vec3::new(12.0, 2.0, 0.0)]
            .into_iter()
            .map(|at| camera.to_screen(at, rect).expect("in view"))
            .collect();
        let around = egui::Rect::from_points(&shown).expand(4.0);
        let (from, to) = (ViewCamera::ndc(around.min, rect), ViewCamera::ndc(around.max, rect));
        let view = camera.view_projection().to_cols_array().map(|value| format!("{value:?}")).join(", ");
        let command = |adding: bool| {
            format!(
                "SelectInBox(view: ({view}), from: ({:?}, {:?}), to: ({:?}, {:?}), adding: {adding})",
                from.x, from.y, to.x, to.y
            )
        };
        run(&mut editor, &dir, &command(false));
        let held = selected(&editor);
        assert_eq!(
            held,
            [r#"placements["post"]"#, r#"instances["crate"]"#, r#"lights["lamp"]"#],
            "exactly those inside"
        );
        run(
            &mut editor,
            &dir,
            r#"SelectObjects([(document: "z/every_kind.zone.ron", path: "rooms[\"cellar\"]")])"#,
        );
        run(&mut editor, &dir, &command(true));
        assert_eq!(selected(&editor).len(), 4, "beside what was");
        assert_same(&text_of(&editor), EVERY_KIND, "selecting edits nothing");
    }

    /// The objects and their index are made once a revision of the document: a selection or a pick makes none, an
    /// edit one, and its undo another.
    #[test]
    fn the_index_is_made_once_a_revision() {
        let (dir, mut editor) = every_kind();
        let first = editor.zone_objects().expect("the zone reads");
        let built = editor.zone_index_built().expect("built");
        assert_eq!((built.handles, first.objects.len()), (25, 19), "every handle of every object");
        let (camera, rect) = view();
        let at = camera.to_screen(Vec3::new(12.0, 0.0, 8.0), rect).expect("in view");
        run(&mut editor, &dir, &click_at(at, false));
        assert!(Arc::ptr_eq(&first, &editor.zone_objects().expect("reads")), "a pick made nothing");
        run(
            &mut editor,
            &dir,
            r#"SetProperty(path: "spawners[\"player_start\"].position[0]", value: "13.0")"#,
        );
        let moved = editor.zone_objects().expect("reads");
        assert!(!Arc::ptr_eq(&first, &moved), "an edit made them again");
        assert!(Arc::ptr_eq(&moved, &editor.zone_objects().expect("reads")), "once");
        run(&mut editor, &dir, "Undo");
        assert_eq!(*editor.zone_objects().expect("reads"), *first, "the undo's are the first's");
    }
}

/// M6 T16a: the sequencer's keys by script, a test a lane kind: a drag writes the key's time alone (a span's two
/// ends), with one undo; onto or past a neighbour it's refused; adding at the playhead holds the lane's value or
/// takes a name, and a face takes a VRM 1.0 preset.
mod sequencer_keys {
    use sapphire_timeline::TimelineDocument;

    use super::*;

    const CUTSCENE: &str =
        include_str!("../../../crates/sapphire_timeline/test_content/cutscene.timeline.ron");

    /// The cutscene with its second camera key focused on the hero, for the focus lane.
    fn focused() -> String {
        CUTSCENE.replacen(
            "fov_degrees: 30.0, ease: Smooth)",
            r#"fov_degrees: 30.0, ease: Smooth, focus: Some((on: Role("hero"), near: 1.0, far: 6.0, blur: 0.01)))"#,
            1,
        )
    }

    /// The part of each text that differs, widened to whole numbers.
    fn differing<'a>(old: &'a str, new: &'a str) -> (&'a str, &'a str) {
        let number = |byte: u8| byte.is_ascii_digit() || byte == b'.' || byte == b'-';
        let mut start = old.bytes().zip(new.bytes()).take_while(|(a, b)| a == b).count();
        while start > 0 && number(old.as_bytes()[start - 1]) {
            start -= 1;
        }
        let mut end =
            old[start..].bytes().rev().zip(new[start..].bytes().rev()).take_while(|(a, b)| a == b).count();
        while end > 0 && number(old.as_bytes()[old.len() - end]) {
            end -= 1;
        }
        (&old[start..old.len() - end], &new[start..new.len() - end])
    }

    /// Drags `key` of `text`'s timeline to `to` by a script's gesture, as the pane does a frame at a time, and holds
    /// the text to differing only in the key's time, `old` before and `new` after, and one undo to taking it back.
    #[track_caller]
    fn drags(text: &str, key: &str, to: u32, old: &str, new: &str) {
        let dir = TestDir::new("sequencer_lane");
        let path = dir.write("s/cutscene.timeline.ron", text);
        let mut editor = editor(&dir, Some(&path));
        let step = |to: u32| format!("MoveKey(key: {key}, to: {to})");
        let commands = format!(r#"Begin("move a key"), {}, {}, End, Save"#, step(to + 1), step(to));
        run(&mut editor, &dir, &commands);
        let saved = file(&path);
        assert_eq!(differing(text, &saved), (old, new), "{key}");
        TimelineDocument::from_ron(&saved).expect("it reads").cook().expect("it cooks");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), text, "one undo for the drag");
    }

    #[test]
    fn a_camera_key() {
        drags(CUTSCENE, "(lane: Camera, index: 1)", 120, "2.5", "2.0");
    }

    /// A frame whose time has no short decimal, two in three: the time is the nearest f32 to the frame's, spelled
    /// shortest, and it reads back as that frame.
    #[test]
    fn a_camera_key_on_a_frame_with_a_long_decimal() {
        drags(CUTSCENE, "(lane: Camera, index: 1)", 122, "2.5", "2.0333333");
        let written: f32 = "2.0333333".parse().expect("a number");
        assert_eq!(sapphire_editor::sequence::frame_of(written), 122);
    }

    /// The lanes whose adds and removes go through the document's text as well as its value: a cue, a play and a
    /// look added, and a focus taken off its camera key. Each reads back as worked out (the editor's own check),
    /// cooks, and one undo takes it back to the bytes.
    #[test]
    fn a_cue_a_play_and_a_look_go_in_and_a_focus_comes_out_through_the_text() {
        let text = focused();
        let dir = TestDir::new("sequencer_add_text");
        let path = dir.write("s/cutscene.timeline.ron", &text);
        let mut editor = editor(&dir, Some(&path));
        for (command, what) in [
            (r#"AddKey(lane: Cues, name: Some("bell"), at: 150)"#, "a cue"),
            (r#"AddKey(lane: Plays("hero"), name: Some("bow"), at: 260)"#, "a play"),
            (r#"AddKey(lane: Looks("hero"), name: None, at: 120)"#, "a look"),
            ("RemoveKey((lane: Focus, index: 1))", "a focus"),
        ] {
            run(&mut editor, &dir, &format!("{command}, Save"));
            let saved = file(&path);
            assert_ne!(saved, text, "{what}");
            TimelineDocument::from_ron(&saved).expect("it reads").cook().expect("it cooks");
            run(&mut editor, &dir, "Undo");
            assert_same(&text_of(&editor), &text, &format!("one undo for {what}"));
        }
    }

    #[test]
    fn a_focus_key_is_its_camera_key() {
        drags(&focused(), "(lane: Focus, index: 1)", 135, "2.5", "2.25");
    }

    #[test]
    fn a_post_key() {
        drags(CUTSCENE, "(lane: Post(Exposure), index: 1)", 90, "1.0", "1.5");
    }

    #[test]
    fn a_place() {
        drags(CUTSCENE, r#"(lane: Places("hero"), index: 1)"#, 180, "4.0", "3.0");
    }

    #[test]
    fn a_play_moves_both_its_ends() {
        drags(CUTSCENE, r#"(lane: Plays("hero"), index: 0)"#, 36, "0.5, to: 2.0", "0.6, to: 2.1");
    }

    #[test]
    fn a_face() {
        drags(CUTSCENE, r#"(lane: Faces("hero"), index: 0)"#, 90, "1.0", "1.5");
    }

    #[test]
    fn a_look() {
        drags(CUTSCENE, r#"(lane: Looks("hero"), index: 2)"#, 240, "4.5", "4.0");
    }

    #[test]
    fn a_cue_may_land_on_its_neighbours_time() {
        drags(CUTSCENE, "(lane: Cues, index: 1)", 60, "3.0", "1.0");
    }

    #[test]
    fn a_subtitle_moves_both_its_ends() {
        drags(CUTSCENE, "(lane: Subtitles, index: 1)", 210, "3.0, to: 5.0", "3.5, to: 5.5");
    }

    /// Onto or past a neighbour, past the end or with no such key: refused, and the text is as it was.
    #[test]
    fn a_drag_onto_or_past_a_neighbour_is_refused() {
        let dir = TestDir::new("sequencer_neighbour");
        let path = dir.write("s/cutscene.timeline.ron", CUTSCENE);
        let mut editor = editor(&dir, Some(&path));
        for (command, why) in [
            ("MoveKey(key: (lane: Camera, index: 1), to: 180)", "on or past the key after it, at frame 180"),
            ("MoveKey(key: (lane: Camera, index: 1), to: 0)", "on or past the key before it, at frame 0"),
            ("MoveKey(key: (lane: Cues, index: 1), to: 59)", "past the key before it"),
            ("MoveKey(key: (lane: Subtitles, index: 0), to: 61)", "the key after it"),
            ("MoveKey(key: (lane: Subtitles, index: 1), to: 241)", "past the timeline's end"),
            (r#"MoveKey(key: (lane: Faces("villain"), index: 0), to: 10)"#, "has no key 0"),
            (r#"MoveKey(key: (lane: Faces("nobody"), index: 0), to: 10)"#, "no character `nobody`"),
        ] {
            let refusal = refused(&mut editor, command);
            assert!(refusal.contains(why), "{command}: {refusal}");
        }
        assert_same(&text_of(&editor), CUTSCENE, "a refused drag moves nothing");
    }

    /// Adding at the playhead: a held lane's value, one undo; a face by any preset, which cooks clean, and none by
    /// another name; and removing takes a key away.
    #[test]
    fn a_key_added_at_the_playhead_holds_its_lane_or_takes_its_name() {
        let dir = TestDir::new("sequencer_add_lanes");
        let path = dir.write("s/cutscene.timeline.ron", CUTSCENE);
        let mut editor = editor(&dir, Some(&path));
        let value = |editor: &Editor| TimelineDocument::from_ron(&text_of(editor)).expect("it reads");
        run(&mut editor, &dir, r#"Scrub(150), AddKey(lane: Places("hero"), name: None, at: 150)"#);
        let place = value(&editor).characters[0].places[1];
        assert_eq!(place.at, 2.5);
        // 2.5 s of the stretch from 0 to 4 s, eased smooth: 0.625 of the way, eased to 0.68359375.
        assert!((place.position[0] - 0.683_593_75).abs() < 1e-6, "along its smooth stretch: {place:?}");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), CUTSCENE, "one undo for the add");

        run(
            &mut editor,
            &dir,
            r#"Scrub(120), AddKey(lane: Faces("hero"), name: Some("relaxed"), at: 120), Save"#,
        );
        let face = &value(&editor).characters[0].faces[1];
        assert_eq!((face.at, face.expression.as_str(), face.weight), (2.0, "relaxed", 1.0));
        TimelineDocument::from_ron(&file(&path)).expect("it reads").cook().expect("it cooks");
        assert!(
            refused(&mut editor, r#"AddKey(lane: Faces("hero"), name: Some("sad"), at: 120)"#)
                .contains("has a key at frame 120")
        );
        run(&mut editor, &dir, "Scrub(150)");
        let grin = refused(&mut editor, r#"AddKey(lane: Faces("hero"), name: Some("grin"), at: 150)"#);
        assert!(grin.contains("no VRM 1.0 expression preset"), "{grin}");
        assert!(
            refused(&mut editor, r#"AddKey(lane: Faces("hero"), name: None, at: 150)"#)
                .contains("takes a VRM 1.0")
        );

        run(&mut editor, &dir, r#"RemoveKey((lane: Faces("hero"), index: 1)), Save"#);
        assert_eq!(value(&editor), TimelineDocument::from_ron(CUTSCENE).expect("it reads"), "gone again");
        assert!(refused(&mut editor, "RemoveKey((lane: Camera, index: 7))").contains("has no key 7"));
    }
}

/// The audio pane's audition (M6 U12a): `audition.rs`'s kittests, by commands alone, on the offline mixer and the
/// test's own cook.
mod audition {
    use sapphire_assets::cue::Cue;
    use sapphire_audio::{OfflineOutput, ScoreAdded};
    use sapphire_editor::audition::{Audition, FIRE_SEED, Reloaded};

    use sapphire_assets::cue::SILENCE_DB;
    use sapphire_audio::BusLevel;
    use sapphire_render::quality::TierId;
    use sapphire_stage::audio::voice_caps;

    use super::audition_cook::{
        Audition as Content, BRIGHT_TAKE, DESK_SNAPSHOT, Device, OTHER_TAKE, SOUNDS, STEM, StandIn, TAKE,
        brightness_db, cue_text, desk_mix, kept, level_db, mix, music_level, picks, score, score_on,
        slow_motion_of, take_level_db,
    };
    use super::*;

    /// An editor looking under `content`'s root, its cook `content`'s, with an offline audition in its slot.
    fn auditioning(content: &Content) -> Editor {
        let mut editor = Editor::new(Options {
            file: None,
            content: Some(content.cook.clone()),
            link: Some("127.0.0.1:9".parse().expect("an address")),
            pipeline: None,
            game: None,
        });
        editor.documents_mut().set_roots(vec![content.root.clone()]);
        editor.documents_mut().rescan().expect("a look");
        editor.set_audio_slot(Box::new(Audition::offline()));
        editor
    }

    fn audition(editor: &mut Editor) -> &mut Audition<OfflineOutput> {
        editor.audio_slot::<Audition<OfflineOutput>>().expect("the offline audition")
    }

    /// How loud the audition plays over one time round the take, from a tenth of a second on.
    fn loop_level(editor: &mut Editor) -> f32 {
        let take = audition(editor).sound(SOUNDS[0]).expect("held").seconds;
        let samples = audition(editor).render((48_000.0 * (0.1 + take)) as usize);
        level_db(&samples, 2 * 4_800)
    }

    #[test]
    fn an_edited_cue_auditions_as_cooked_and_fires_twenty_seeded_picks() {
        let dir = TestDir::new("audition_edited");
        let content = Content::new(&dir.0);
        content.cook(&mix(false), &score(-12.0, 120.0), false);
        let mut editor = auditioning(&content);
        run(
            &mut editor,
            &dir,
            r#"OpenPane(Audio), SelectAudio(Cue("content/a/swell.cue.ron")), AuditionFire"#,
        );
        let cue = Cue::from_document(&cue_text(-20.0, -12.0)).expect("the cue");
        let fired: Vec<Vec<_>> =
            audition(&mut editor).fired().iter().map(|fired| fired.sounds.clone()).collect();
        assert_eq!(fired, picks(&cue, FIRE_SEED));

        run(&mut editor, &dir, "AuditionStop, AuditionPlay");
        let before = loop_level(&mut editor);
        editor.cook_with(Box::new(StandIn(content.clone())));
        run(
            &mut editor,
            &dir,
            r#"SetProperty(path: "volume_db[0]", value: "-32.0"), SetProperty(path: "volume_db[1]", value: "-32.0"),
            Save"#,
        );
        editor.finish_cooks();
        assert_eq!(editor.cooks_landed(), 1);
        run(&mut editor, &dir, "AuditionStop, AuditionPlay");
        let after = loop_level(&mut editor);
        assert!((after - before + 12.0).abs() < 0.5, "{before} dB, then {after} dB");

        run(&mut editor, &dir, r#"AuditionParameter(name: "swell", value: 0.0)"#);
        let swelled = loop_level(&mut editor);
        assert!((swelled - after + 12.0).abs() < 0.5, "{after} dB, then {swelled} dB");
    }

    #[test]
    fn a_reloaded_cue_follows_or_holds_and_a_broken_mix_keeps_the_last() {
        let dir = TestDir::new("audition_reloaded");
        let content = Content::new(&dir.0);
        let drone = score(-12.0, 120.0);
        content.cook(&mix(false), &drone, false);
        let mut editor = auditioning(&content);
        run(
            &mut editor,
            &dir,
            r#"OpenPane(Audio), SelectAudio(Cue("content/a/swell.cue.ron")), AuditionPlay"#,
        );
        let id = content.cue_id();
        // A command looks at the cook at once: this one sets what the curve reads by default.
        let look = r#"AuditionParameter(name: "swell", value: 1.0)"#;

        fs::write(&content.cue, cue_text(-26.0, -12.0)).expect("someone's save");
        content.cook(&mix(false), &drone, false);
        run(&mut editor, &dir, look);
        assert_eq!(audition(&mut editor).reloaded(id), Some(Reloaded::Following));
        assert_eq!(audition(&mut editor).mixer().expect("open").stats().voices_following, 1);

        run(&mut editor, &dir, "AuditionStop");
        fs::write(&content.cue, cue_text(-26.0, -6.0)).expect("someone's save");
        content.cook(&mix(false), &drone, false);
        run(&mut editor, &dir, look);
        assert_eq!(audition(&mut editor).reloaded(id), Some(Reloaded::Quiet), "no voice of it plays");
        run(&mut editor, &dir, "AuditionPlay");

        fs::write(&content.cue, cue_text(-26.0, -12.0)).expect("someone's save");
        content.cook(&mix(false), &drone, false);
        run(&mut editor, &dir, look);
        assert_eq!(audition(&mut editor).reloaded(id), Some(Reloaded::Holding));
        assert_eq!(audition(&mut editor).mixer().expect("open").cue_voices(id), (1, 0));
        run(&mut editor, &dir, "AuditionPlay");
        assert_eq!(audition(&mut editor).mixer().expect("open").cue_voices(id), (2, 1));
        assert_eq!(
            audition(&mut editor).reloaded(id),
            Some(Reloaded::Holding),
            "a voice the reload saw plays"
        );
        run(&mut editor, &dir, "AuditionFire");
        assert_eq!(audition(&mut editor).reloaded(id), None, "Fire's own clear");
        fs::write(&content.cue, cue_text(-26.0, -6.0)).expect("someone's save");
        content.cook(&mix(false), &drone, false);
        run(&mut editor, &dir, look);
        assert_eq!(audition(&mut editor).reloaded(id), Some(Reloaded::Holding));
        run(&mut editor, &dir, "AuditionStop");
        assert_eq!(audition(&mut editor).reloaded(id), None, "Stop's clear");
        run(&mut editor, &dir, "AuditionPlay");

        content.cook(&mix(true), &drone, false);
        run(&mut editor, &dir, look);
        assert!(audition(&mut editor).mix_problem().expect("refused").contains("the last"));
        assert_eq!(audition(&mut editor).mix(), Some(&mix(false)));

        content.cook(&mix(false), &drone, true);
        run(&mut editor, &dir, look);
        let held = audition(&mut editor).sound(SOUNDS[0]).expect("held").holding;
        assert_eq!(held, sapphire_audio::Holding::Streamed, "a line's take streams");
    }

    #[test]
    fn an_unknown_phase_never_replaces_the_audition_request() {
        let dir = TestDir::new("audition_bad_phase");
        let content = Content::new(&dir.0);
        let mut drone = score(-12.0, 120.0);
        content.cook(&mix(false), &drone, false);
        let mut editor = auditioning(&content);
        let music = |phase: &str| {
            Command::AuditionMusic { score: content.score.clone(), phase: phase.into() }.to_text()
        };
        let why = refused(&mut editor, &music("runing"));
        assert!(why.contains("runing") && why.contains("running"), "{why}");
        assert!(audition(&mut editor).sound(STEM).is_none());
        run(&mut editor, &dir, &music("running"));
        let _ = audition(&mut editor).render(9_600);
        drone.phases[0].name = "walking".into();
        content.cook(&mix(false), &drone, false);
        let why = refused(&mut editor, &music("running"));
        assert!(why.contains("running") && why.contains("walking"), "{why}");
        let mixer = audition(&mut editor).mixer().expect("offline");
        assert!(mixer.music_holds(STEM));
        assert_eq!(mixer.stats().music_unknown_phases, 0);
        run(&mut editor, &dir, &music("walking"));
    }

    #[test]
    fn a_score_saved_as_it_plays_swaps_in_place_or_restarts() {
        let dir = TestDir::new("audition_score");
        let content = Content::new(&dir.0);
        content.cook(&mix(false), &score(-12.0, 120.0), false);
        let mut editor = auditioning(&content);
        run(
            &mut editor,
            &dir,
            r#"OpenPane(Audio), SelectAudio(Bus("music")),
            AuditionMusic(score: "content/music/drone.score.ron", phase: "running")"#,
        );
        let _ = audition(&mut editor).render(9_600);
        let look = r#"AuditionParameter(name: "swell", value: 1.0)"#;
        content.cook(&mix(false), &score(-9.0, 120.0), false);
        run(&mut editor, &dir, look);
        assert_eq!(audition(&mut editor).score_added(), Some(ScoreAdded::InPlace));
        content.cook(&mix(false), &score(-9.0, 90.0), false);
        run(&mut editor, &dir, look);
        assert_eq!(audition(&mut editor).score_added(), Some(ScoreAdded::Restarted));
        assert!(
            refused(&mut editor, r#"AuditionMusic(score: "content/music/none.score.ron", phase: "x")"#)
                .contains("no sidecar")
        );
        assert!(refused(&mut editor, "AuditionPlay").contains("pick a cue"), "a bus is picked");
    }

    #[test]
    fn a_looped_cue_a_cooked_zone_names_streams_as_its_loop() {
        let dir = TestDir::new("audition_zone");
        let content = Content::new(&dir.0);
        content.cook_in_a_zone(&mix(false), &score(-12.0, 120.0));
        let mut editor = auditioning(&content);
        run(
            &mut editor,
            &dir,
            r#"OpenPane(Audio), SelectAudio(Cue("content/a/swell.cue.ron")), AuditionPlay"#,
        );
        let sound = audition(&mut editor).sound(SOUNDS[0]).expect("held");
        assert_eq!(sound.holding, sapphire_audio::Holding::Streamed);
    }

    #[test]
    fn a_sound_an_effect_and_a_stem_share_is_held_whole() {
        let dir = TestDir::new("audition_shared");
        let content = Content::new(&dir.0);
        content.cook(&mix(false), &score_on(SOUNDS[0], -12.0, 120.0), false);
        let mut editor = auditioning(&content);
        run(
            &mut editor,
            &dir,
            r#"OpenPane(Audio), SelectAudio(Cue("content/a/swell.cue.ron")), AuditionStop, SelectAudio(Bus("music")),
            AuditionMusic(score: "content/music/drone.score.ron", phase: "running")"#,
        );
        let whole = sapphire_audio::Holding::Whole(sapphire_audio::WholeBecause::Effect);
        assert_eq!(audition(&mut editor).sound(SOUNDS[0]).expect("held").holding, whole);
    }

    #[test]
    fn a_stem_recooked_as_its_score_plays_restarts_it() {
        let dir = TestDir::new("audition_stem");
        let content = Content::new(&dir.0);
        let drone = score(-12.0, 120.0);
        content.cook(&mix(false), &drone, false);
        let mut editor = auditioning(&content);
        run(
            &mut editor,
            &dir,
            r#"OpenPane(Audio), SelectAudio(Cue("content/a/swell.cue.ron")), AuditionStop, SelectAudio(Bus("music")),
            AuditionMusic(score: "content/music/drone.score.ron", phase: "running")"#,
        );
        let stem = audition(&mut editor).sound(STEM).expect("held");
        assert!(stem.holding == sapphire_audio::Holding::Streamed && stem.waveform.is_empty());
        let mut clock = 0.0;
        let before = music_level(audition(&mut editor), &mut clock, 1.0, 4.0);
        let look = r#"AuditionParameter(name: "swell", value: 1.0)"#;
        content.cook(&mix(false), &drone, false);
        run(&mut editor, &dir, look);
        assert_eq!(audition(&mut editor).score_added(), None);
        assert!(!audition(&mut editor).stem_recooked());
        content.cook_with_take(&mix(false), &drone, false, OTHER_TAKE);
        run(&mut editor, &dir, look);
        assert!(audition(&mut editor).stem_recooked());
        assert_eq!(audition(&mut editor).score_added(), Some(ScoreAdded::Restarted));
        let after = music_level(audition(&mut editor), &mut clock, 2.0, 4.0);
        let takes = take_level_db(OTHER_TAKE) - take_level_db(TAKE);
        assert!((after - before - takes).abs() < 0.6, "{before} dB, then {after} dB: {takes} dB apart");
        assert!(takes.abs() > 1.0 && (after - before).abs() > 1.0, "{before} dB, then {after} dB: heard");
    }

    /// Moves the audition on a second, a quarter at a time, as the editor's frames do, rendering nothing: what lets a
    /// snapshot asked for come in.
    fn settle(editor: &mut Editor, clock: &mut f64) {
        for _ in 0..4 {
            *clock += 0.25;
            audition(editor).tick(*clock);
        }
    }

    /// `audition.rs`'s `sfx_level_after`.
    fn sfx_level_after(editor: &mut Editor, loops: usize) -> (BusLevel, f32) {
        let take = audition(editor).sound(SOUNDS[0]).expect("held").seconds;
        let frames = (take * 48_000.0).round() as usize;
        let mut rendered = Vec::new();
        for _ in 0..loops {
            // The meter's peak taken before the last loop, so it's that loop's.
            let _ = audition(editor).mixer().expect("open").bus_level(Bus::Sfx.index());
            rendered = audition(editor).render(frames);
        }
        let level = audition(editor).mixer().expect("open").bus_level(Bus::Sfx.index()).expect("metered");
        (level, level_db(&rendered, 0))
    }

    #[test]
    fn a_snapshot_toggled_on_the_desk_moves_its_buses_by_its_offsets() {
        let dir = TestDir::new("desk_snapshot");
        let content = Content::new(&dir.0);
        content.cook(&desk_mix(), &score(-12.0, 120.0), false);
        let mut editor = auditioning(&content);
        run(
            &mut editor,
            &dir,
            r#"OpenPane(Audio), SelectAudio(Cue("content/a/swell.cue.ron")), AuditionPlay"#,
        );
        let mut clock = 0.0;
        settle(&mut editor, &mut clock);
        let (before, before_heard) = sfx_level_after(&mut editor, 2);
        assert!(before.rms_db > SILENCE_DB + 10.0, "{before:?}");

        run(&mut editor, &dir, &format!(r#"AuditionSnapshot(name: "{DESK_SNAPSHOT}", on: true)"#));
        settle(&mut editor, &mut clock);
        let (down, down_heard) = sfx_level_after(&mut editor, 2);
        assert!((down.rms_db - before.rms_db + 6.0).abs() < 0.1, "{before:?}, then {down:?}");
        assert!(
            (down_heard - before_heard + 6.0).abs() < 0.1,
            "rendered {before_heard} dB, then {down_heard} dB"
        );

        run(
            &mut editor,
            &dir,
            &format!(
                r#"AuditionSnapshot(name: "{DESK_SNAPSHOT}", on: false), AuditionSnapshot(name: "pause", on: true)"#
            ),
        );
        settle(&mut editor, &mut clock);
        assert_eq!(sfx_level_after(&mut editor, 1).0, BusLevel::SILENT);

        run(&mut editor, &dir, r#"AuditionSnapshot(name: "pause", on: false)"#);
        settle(&mut editor, &mut clock);
        settle(&mut editor, &mut clock);
        // The pause held the voice where it was, so the loop's place has moved: its peak over a whole loop is the same.
        let (back, back_heard) = sfx_level_after(&mut editor, 2);
        assert!((back.peak_db - before.peak_db).abs() < 0.1, "{before:?}, then {back:?}");
        assert!((back_heard - before_heard).abs() < 0.1, "rendered {before_heard} dB, then {back_heard} dB");
        let refused = editor.run(Command::AuditionSnapshot { name: "nope".to_owned(), on: true });
        assert!(refused.is_err_and(|why| why.contains("no snapshot `nope`")));
    }

    #[test]
    fn the_desk_follows_the_recooked_snapshot_driver() {
        use sapphire_assets::mix::SnapshotDriver;
        let dir = TestDir::new("recooked_driver");
        let content = Content::new(&dir.0);
        let mut desk = mix(false);
        let drone = score(-12.0, 120.0);
        content.cook(&desk, &drone, false);
        let mut editor = auditioning(&content);
        run(
            &mut editor,
            &dir,
            r#"OpenPane(Audio), SelectAudio(Cue("content/a/swell.cue.ron")), AuditionSnapshot(name: "slow_motion", on: true)"#,
        );
        let mut clock = 0.0;
        for driver in [SnapshotDriver::WorldTimeScale { floor: 0.8 }, SnapshotDriver::Asked] {
            desk.snapshots.iter_mut().find(|s| s.name == "slow_motion").unwrap().driver = driver;
            content.cook(&desk, &drone, false);
            run(&mut editor, &dir, "AuditionPlay");
            settle(&mut editor, &mut clock);
            let [depth, low_pass, pitch] = slow_motion_of(audition(&mut editor));
            assert!(depth > 0.999 && (low_pass - 900.0).abs() < 1.0 && (pitch - 0.75).abs() < 1e-3);
        }
        desk.snapshots.retain(|s| s.name != "slow_motion");
        content.cook(&desk, &drone, false);
        run(&mut editor, &dir, "AuditionPlay");
        assert_eq!(audition(&mut editor).snapshots().count(), 0);
    }

    #[test]
    fn slow_motion_toggled_on_the_desk_is_heard() {
        let dir = TestDir::new("desk_slow");
        let content = Content::new(&dir.0);
        content.cook_with_take(&mix(false), &score(-12.0, 120.0), false, BRIGHT_TAKE);
        let mut editor = auditioning(&content);
        run(
            &mut editor,
            &dir,
            r#"OpenPane(Audio), SelectAudio(Cue("content/a/swell.cue.ron")), AuditionPlay"#,
        );
        let mut clock = 0.0;
        settle(&mut editor, &mut clock);
        let take = audition(&mut editor).sound(SOUNDS[0]).expect("held").seconds;
        let frames = (take * 48_000.0) as usize;
        let before = brightness_db(&audition(&mut editor).render(frames));
        run(&mut editor, &dir, r#"AuditionSnapshot(name: "slow_motion", on: true)"#);
        settle(&mut editor, &mut clock);
        let [depth, low_pass, pitch] = slow_motion_of(audition(&mut editor));
        assert!(depth > 0.999 && (low_pass - 900.0).abs() < 1.0 && (pitch - 0.75).abs() < 1e-3);
        let _ = audition(&mut editor).render(24_000);
        let slowed = brightness_db(&audition(&mut editor).render(frames));
        assert!(slowed < before - 6.0, "{before} dB, then {slowed} dB");
        run(&mut editor, &dir, r#"AuditionSnapshot(name: "slow_motion", on: false)"#);
        settle(&mut editor, &mut clock);
        settle(&mut editor, &mut clock);
        let [depth, low_pass, pitch] = slow_motion_of(audition(&mut editor));
        assert!(depth < 1e-3 && low_pass > 19_000.0 && (pitch - 1.0).abs() < 1e-3);
        let _ = audition(&mut editor).render(24_000);
        let back = brightness_db(&audition(&mut editor).render(frames));
        assert!((back - before).abs() < 0.3, "{before} dB, then {back} dB");
    }

    #[test]
    fn whats_playing_lists_a_storms_kept_voices_and_the_counts_are_the_stats() {
        let dir = TestDir::new("desk_storm");
        let content = Content::new(&dir.0);
        content.cook(&mix(false), &score(-12.0, 120.0), false);
        let mut editor = auditioning(&content);
        run(
            &mut editor,
            &dir,
            r#"OpenPane(Audio), SelectAudio(Cue("content/a/swell.cue.ron")), AuditionStorm(count: 200, tier: "mobile-low")"#,
        );
        let caps = voice_caps(TierId::MobileLow);
        let cue = Cue::from_document(&cue_text(-20.0, -12.0)).expect("the cue");
        let mixer = audition(&mut editor).mixer().expect("open");
        let listed: Vec<bool> = mixer.playing().map(|voice| voice.real).collect();
        assert_eq!(listed, kept(&cue, 200, caps), "as U3 keeps them");
        let (counts, stats) = (mixer.voice_counts(), mixer.stats());
        assert_eq!(counts.real.iter().sum::<u32>() + counts.ending, stats.voices);
        assert_eq!(counts.virtual_voices.iter().sum::<u32>(), stats.virtual_voices);
        assert_eq!(counts.real[Bus::Sfx.index()], u32::from(caps.real));
        assert_eq!(counts.virtual_voices[Bus::Sfx.index()], u32::from(caps.virtual_voices));
    }

    #[test]
    fn the_desk_shows_a_devices_audio_beside_the_auditions() {
        let dir = TestDir::new("desk_device");
        let content = Content::new(&dir.0);
        content.cook(&mix(false), &score(-12.0, 120.0), false);
        let device = Device::start(content.cue_id(), -14.0);
        let mut editor = auditioning(&content);
        run(&mut editor, &dir, &format!(r#"Link("{}"), WatchDeviceAudio(true)"#, device.address));
        let started = Stopwatch::start();
        let report = loop {
            editor.poll(started.elapsed().as_secs_f64());
            if let Some(report) = editor.link().device_audio() {
                break report.clone();
            }
            assert!(started.elapsed() < Duration::from_secs(60), "{:?}", editor.link().audio_trouble());
            std::thread::sleep(Duration::from_millis(10));
        };
        let sfx = report.buses.iter().find(|bus| bus.name == "sfx").expect("its effects bus");
        assert_eq!((sfx.rms_db, sfx.peak_db), (Some(-14.0), Some(-11.0)));
        assert_eq!(report.voices.len(), 1);
        assert_eq!(report.voices[0].cue, content.cue_id());
        run(&mut editor, &dir, "WatchDeviceAudio(false)");
        assert!(editor.link().device_audio().is_none(), "its figures go");
        drop(device);
    }
}

/// Foliage strokes and the foliage pane (M6 G7), in commands, with no window: a rule's edit and two strokes, each a
/// step, every file's bytes through undo and redo, saved and cooked twice to the same sets, and the pane's plan as a
/// `--run … --capture` of the editor's binary draws it.
mod foliage {
    use std::collections::BTreeMap;

    use sapphire_zone::foliage::edit;
    use sapphire_zone::grid::CellCoord;

    use super::foliage_cook::{GRID, GROVE, Grove, StandIn, editor as on_the_grove, plan_of, tiles_of};
    use super::*;

    /// The rule's edit and the two strokes: the ferns struck out of a clearing, then brought back to half in part of
    /// it, each one step.
    const STEPS: [&str; 3] = [
        r#"Begin("edit a foliage rule"), SetProperty(path: "rules[1].per_100m2", value: "16.0"), End"#,
        r#"FoliageStroke(kind: "fern", from: (-20.0, -6.0), to: (6.0, -6.0), radius: 7.0, density: 0)"#,
        r#"FoliageStroke(kind: "fern", from: (-8.0, -6.0), to: (-8.0, -6.0), radius: 6.0, density: 128)"#,
    ];

    /// The cell of a tile by its file's name, `grove.<x>.<z>.foliagetile`.
    fn cell_of(path: &Path) -> CellCoord {
        let name = path.file_name().and_then(|name| name.to_str()).expect("a name");
        let parts: Vec<&str> = name.split('.').collect();
        CellCoord { x: parts[1].parse().expect("x"), z: parts[2].parse().expect("z") }
    }

    /// Every file the editor holds, as bytes: the document's text and each tile's, a tile that isn't open yet as a
    /// new one, every kind as its rules place it, which is what one is made as.
    fn files(editor: &mut Editor, tiles: &[PathBuf]) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut files = BTreeMap::new();
        let documents = editor.documents();
        for id in documents.ids() {
            let path = documents.path(id).expect("a file").to_owned();
            let bytes = match documents.binary(id) {
                Some(binary) => binary.bytes().to_vec(),
                None => documents.any(id).expect("open").text().as_bytes().to_vec(),
            };
            files.insert(path, bytes);
        }
        for tile in tiles {
            files.entry(tile.clone()).or_insert_with(|| edit::new_tile(GRID, cell_of(tile)));
        }
        files
    }

    #[test]
    fn a_scripted_foliage_edit_round_trips_every_files_bytes_and_cooks_the_same_twice() {
        let dir = TestDir::new("foliage_round_trip");
        let grove = Grove::new(&dir.0);
        let before = grove.cook();
        let mut editor = on_the_grove(&grove);
        editor.cook_with(Box::new(StandIn(grove.clone())));
        // Every tile the strokes make, so a state before one is made has it as it's made.
        let mut seen = vec![files(&mut editor, &[])];
        for step in STEPS {
            run(&mut editor, &dir, step);
            seen.push(files(&mut editor, &[]));
        }
        let tiles: Vec<PathBuf> = seen
            .last()
            .expect("the end")
            .keys()
            .filter(|path| path.extension().is_some_and(|e| e == "foliagetile"))
            .cloned()
            .collect();
        assert_eq!(tiles.len(), 4, "the clearing crosses four cells: {tiles:?}");
        let seen: Vec<_> = seen
            .iter()
            .map(|files| {
                let mut files = files.clone();
                for tile in &tiles {
                    files.entry(tile.clone()).or_insert_with(|| edit::new_tile(GRID, cell_of(tile)));
                }
                files
            })
            .collect();
        for at in (0..STEPS.len()).rev() {
            run(&mut editor, &dir, "Undo");
            assert!(files(&mut editor, &tiles) == seen[at], "undone to {at}: every file's bytes");
        }
        for (at, expected) in seen.iter().enumerate().skip(1) {
            run(&mut editor, &dir, "Redo");
            assert!(files(&mut editor, &tiles) == *expected, "redone to {at}: every file's bytes");
        }

        run(&mut editor, &dir, "SaveAll");
        editor.finish_cooks();
        assert_eq!(editor.cooks_landed(), 1, "{:?}", editor.notice());
        for (path, bytes) in seen.last().expect("the end") {
            assert!(&fs::read(path).expect("saved") == bytes, "{} saved as held", path.display());
        }
        let cook = sapphire_editor::cooked::Cook::open(&grove.cook).expect("the cook");
        let cooked: BTreeMap<CellCoord, Vec<u8>> = before
            .keys()
            .map(|cell| (*cell, cook.read(Grove::set_id(*cell)).expect("reads").expect("its set").to_vec()))
            .collect();
        assert!(cooked == grove.cook(), "a second cook makes the same bytes");
        let moved: Vec<_> =
            cooked.iter().filter(|(cell, set)| before[cell] != **set).map(|(cell, _)| *cell).collect();
        assert!(!moved.is_empty(), "the edits moved some cells");

        // Undone whole and saved, the document is its bytes again; each tile the strokes made is left on disk,
        // new, every kind as the rules place it, which cooks as no tile and the next stroke there takes up again.
        for _ in STEPS {
            run(&mut editor, &dir, "Undo");
        }
        run(&mut editor, &dir, "SaveAll");
        assert_same(&file(&grove.foliage), GROVE, "undone and saved");
        for tile in &tiles {
            assert!(
                fs::read(tile).expect("left") == edit::new_tile(GRID, cell_of(tile)),
                "{} new",
                tile.display()
            );
        }
    }

    /// The grove cooked, open, its cook the stand-in's.
    fn cooked(dir: &TestDir) -> (Editor, Grove) {
        let grove = Grove::new(&dir.0);
        grove.cook();
        let editor = on_the_grove(&grove);
        (editor, grove)
    }

    /// Oaks struck out of cell (0, 0), and ferns out of another part of it.
    const OAKS: &str =
        r#"FoliageStroke(kind: "oak", from: (8.0, 16.0), to: (24.0, 16.0), radius: 4.0, density: 0)"#;
    const FERNS: &str =
        r#"FoliageStroke(kind: "fern", from: (10.0, 10.0), to: (20.0, 10.0), radius: 3.0, density: 0)"#;
    const FERNS_BACK: &str =
        r#"FoliageStroke(kind: "fern", from: (12.0, 10.0), to: (12.0, 10.0), radius: 2.0, density: 255)"#;
    const DENSITY: &str = r#"SetProperty(path: "rules[1].per_100m2", value: "12.0")"#;

    /// The bytes of cell (0, 0)'s tile, as the editor holds it.
    fn tile_bytes(editor: &Editor) -> Vec<u8> {
        let (_, id) = tiles_of(&text_of(editor))[0];
        editor.documents().binary(id).expect("open").bytes().to_vec()
    }

    #[test]
    fn keeping_a_foliage_tile_over_bad_bytes_waits_for_save() {
        let dir = TestDir::new("foliage_conflict");
        let (mut editor, _grove) = cooked(&dir);
        run(&mut editor, &dir, OAKS);
        let (_, id) = tiles_of(&text_of(&editor))[0];
        let mine = tile_bytes(&editor);
        let path = editor.documents().path(id).expect("tile").to_owned();
        let undo = editor.history_labels();
        fs::write(&path, b"bad tile").expect("external change");
        refused(&mut editor, "Save");
        editor.run(Command::TakeTile(id)).expect_err("invalid bytes");
        assert!(editor.documents().conflict(id).is_some());
        editor.run(Command::KeepTile(id)).expect("keep");
        assert_eq!(editor.history_labels(), undo);
        assert_eq!(fs::read(&path).expect("unchanged"), b"bad tile");
        run(&mut editor, &dir, "Save");
        assert_eq!(fs::read(&path).expect("written"), mine);
    }

    /// A stroke undone leaves its new tile's file, which the same stroke again takes up rather than refusing: one
    /// step, the tile back to new and painted, named again (a fix after its review).
    #[test]
    fn a_stroke_undone_and_stroked_again_takes_up_its_tile() {
        let dir = TestDir::new("foliage_again");
        let (mut editor, _grove) = cooked(&dir);
        run(&mut editor, &dir, OAKS);
        let (stroked, painted) = (text_of(&editor), tile_bytes(&editor));
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), GROVE, "undone");
        run(&mut editor, &dir, OAKS);
        assert_same(&text_of(&editor), &stroked, "the same tile named again");
        assert_eq!(tile_bytes(&editor), painted, "painted as before");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), GROVE, "one step");

        // A new session, the tile's file still there from the last: taken up too.
        run(&mut editor, &dir, "SaveAll");
        let grove = Grove {
            root: dir.0.join("content"),
            cook: dir.0.join("cook"),
            foliage: dir.0.join("content/g/grove.foliage.ron"),
            instance: None,
            terrain: false,
        };
        let mut again = on_the_grove(&grove);
        run(&mut again, &dir, OAKS);
        assert_same(&text_of(&again), &stroked, "named again in a new session");
        assert_eq!(tile_bytes(&again), painted);
    }

    /// A number typed while a stroke into a named tile is the newest step: undo takes the typing, and the stroke
    /// stays (a fix after its review).
    #[test]
    fn undo_while_typing_takes_the_typing_not_an_older_stroke() {
        let dir = TestDir::new("foliage_typing");
        let (mut editor, _grove) = cooked(&dir);
        run(&mut editor, &dir, OAKS);
        run(&mut editor, &dir, FERNS);
        let (stroked, ferns_out) = (text_of(&editor), tile_bytes(&editor));
        run(&mut editor, &dir, &format!(r#"Begin("edit a foliage rule"), {DENSITY}, Undo"#));
        assert_same(&text_of(&editor), &stroked, "the typing went");
        assert_eq!(tile_bytes(&editor), ferns_out, "the stroke stayed");
    }

    /// A stroke refused part way, by a cell whose tile's place holds a file that isn't one, leaves the tile it made
    /// in the cell before; the same stroke into that cell alone takes the file up, painted as a new tile would be,
    /// and the file in the way is untouched (a fix after its review).
    #[test]
    fn a_stroke_refused_part_way_leaves_a_tile_the_next_takes_up() {
        let dir = TestDir::new("foliage_refused");
        let (mut editor, grove) = cooked(&dir);
        let folder = grove.foliage.parent().expect("a folder").to_owned();
        let (made, blocked) = (folder.join("grove.0.0.foliagetile"), folder.join("grove.1.0.foliagetile"));
        fs::write(&blocked, b"not a tile").expect("in the way");
        let across =
            r#"FoliageStroke(kind: "oak", from: (8.0, 16.0), to: (40.0, 16.0), radius: 4.0, density: 0)"#;
        refused(&mut editor, across);
        assert_same(&text_of(&editor), GROVE, "refused whole");
        let cell = CellCoord { x: 0, z: 0 };
        assert!(fs::read(&made).expect("left") == edit::new_tile(GRID, cell), "left new");

        run(&mut editor, &dir, OAKS);
        let tiles = tiles_of(&text_of(&editor));
        assert_eq!(tiles.len(), 1, "one tile named");
        assert_eq!(editor.documents().path(tiles[0].1), Some(made.as_path()), "the file left, taken up");
        let mut painted = edit::new_tile(GRID, cell);
        let oaks = edit::Stroke { from: [8.0, 16.0], to: [24.0, 16.0], radius: 4.0, density: 0 };
        let writes = edit::paint(&edit::StrokeTile::read(&painted).expect("reads"), GRID, "oak", &oaks);
        edit::apply(&mut painted, &writes.expect("paints"));
        assert_eq!(tile_bytes(&editor), painted, "painted as a new tile");
        assert_eq!(fs::read(&blocked).expect("there"), b"not a tile");
    }

    /// A stroke into a tile the document already names, saved by Save and push (Cmd+S) rather than Save all,
    /// writes the tile too: the step is the tile's alone, and a save of the document takes its tiles with it
    /// (a fix after its second review). Closed, the tiles go with the document.
    #[test]
    fn save_and_push_writes_the_tiles_a_stroke_painted() {
        let dir = TestDir::new("foliage_save_push");
        let (mut editor, grove) = cooked(&dir);
        run(&mut editor, &dir, &format!("{OAKS}, SaveAll"));
        let named = text_of(&editor);
        let (_, id) = tiles_of(&named)[0];
        let tile = editor.documents().path(id).expect("a file").to_owned();
        run(&mut editor, &dir, &format!("{FERNS}, SaveAndPush"));
        assert_same(&text_of(&editor), &named, "the document names the same tile");
        let painted = tile_bytes(&editor);
        assert_eq!(fs::read(&tile).expect("written"), painted, "the tile saved with its document");
        assert!(!editor.documents().is_dirty(id));

        // A stroke not saved: the title says so though the document itself is clean, closing asks, and Save and
        // close writes the tile.
        run(&mut editor, &dir, FERNS_BACK);
        assert!(!editor.current().expect("a file").is_dirty(), "the stroke is the tile's alone");
        assert!(editor.unsaved(), "the title's `*` is up for a stroke that is the tile's alone");
        run(&mut editor, &dir, "Close");
        let again = tile_bytes(&editor);
        assert_ne!(again, painted);
        run(&mut editor, &dir, "SaveAndClose");
        assert_eq!(fs::read(&tile).expect("written"), again, "saved as the document closed");
        assert!(editor.documents().binary(id).is_none(), "the tile went with its document");
        assert_eq!(fs::read_to_string(&grove.foliage).expect("there"), named);
    }

    /// A tile two open foliage documents name, stroked unsaved, is named by the question closing either asks, and
    /// Close without saving keeps it open with its stroke, as the other's (M6 G7's leftovers). Closing the other,
    /// nothing else names it: asked about, not named as staying.
    #[test]
    fn a_tile_two_open_documents_name_is_named_by_the_close_question() {
        let dir = TestDir::new("foliage_shared");
        let (mut editor, grove) = cooked(&dir);
        run(&mut editor, &dir, &format!("{OAKS}, SaveAll"));
        let (_, tile) = tiles_of(&text_of(&editor))[0];
        let copse = grove.foliage.with_file_name("copse.foliage.ron");
        fs::copy(&grove.foliage, &copse).expect("a copy");
        let id = sapphire_assets::AssetId::from_text("0f011a9e-0000-4000-8000-000000000002");
        let sidecar = sapphire_document::identity::sidecar_text(id, None);
        fs::write(sapphire_document::identity::sidecar_path(&copse), sidecar).expect("its sidecar");
        run(&mut editor, &dir, r#"Open("content/g/copse.foliage.ron"), Open("content/g/grove.foliage.ron")"#);
        run(&mut editor, &dir, &format!("{FERNS}, Close"));
        let note = editor.closing_note().expect("it names the tile");
        assert!(note.starts_with("grove.0.0.foliagetile stays open"), "{note}");
        let ferns = tile_bytes(&editor);
        run(&mut editor, &dir, "CloseWithoutSaving");
        assert_eq!(editor.current().map(|file| file.path()), Some(copse.as_path()), "the other's current");
        let held = editor.documents().binary(tile).expect("still open").bytes().to_vec();
        assert_eq!(held, ferns, "with its stroke");
        assert!(editor.unsaved(), "the other's title says so");

        run(&mut editor, &dir, "Close");
        assert!(editor.closing_note().is_none(), "nothing else names it");
        run(&mut editor, &dir, "CloseWithoutSaving");
        assert!(editor.documents().binary(tile).is_none(), "it went with the last naming it");
    }

    /// A zone and a foliage document open together keep their own histories (M6 G7's leftovers): a new step in
    /// either, after an undo in both, lets go of its own redo, never the other's, whose labels and redo stand.
    #[test]
    fn a_zone_and_a_foliage_document_open_together_keep_their_own_histories() {
        let dir = TestDir::new("foliage_and_zone");
        let (mut editor, _grove) = cooked(&dir);
        dir.write("z/every_kind.zone.ron", include_str!("zones/every_kind.zone.ron"));
        let (zone, foliage) = (r#"Open("z/every_kind.zone.ron")"#, r#"Open("content/g/grove.foliage.ron")"#);
        let spawner = |at: f32| {
            format!(r#"SetProperty(path: "spawners[\"player_start\"].position[2]", value: "{at:?}")"#)
        };
        run(&mut editor, &dir, OAKS);

        // The zone's step undone, then a step in the foliage document after one of its own undone.
        run(&mut editor, &dir, &format!("{zone}, {}", spawner(4.0)));
        let moved = text_of(&editor);
        run(&mut editor, &dir, "Undo");
        let (zone_text, zone_labels) = (text_of(&editor), editor.history_labels());
        assert!(zone_labels.1.is_some(), "the zone's step waits to be redone");
        run(&mut editor, &dir, &format!("{foliage}, {DENSITY}, Undo, {FERNS}"));
        let (stroked, ferns) = (text_of(&editor), tile_bytes(&editor));
        assert_eq!(editor.history_labels().1, None, "the foliage document's own redo let go");
        run(&mut editor, &dir, zone);
        assert_eq!(editor.history_labels(), zone_labels, "the zone's history stands");
        assert_same(&text_of(&editor), &zone_text, "and its text");
        run(&mut editor, &dir, "Redo");
        assert_same(&text_of(&editor), &moved, "its step redone");

        // The mirror: the stroke undone, then a step in the zone.
        run(&mut editor, &dir, &format!("{foliage}, Undo"));
        let foliage_labels = editor.history_labels();
        assert!(foliage_labels.1.is_some(), "the stroke waits to be redone");
        run(&mut editor, &dir, &format!("{zone}, {}", spawner(6.0)));
        run(&mut editor, &dir, foliage);
        assert_eq!(editor.history_labels(), foliage_labels, "the foliage document's history stands");
        run(&mut editor, &dir, "Redo");
        assert_same(&text_of(&editor), &stroked, "the stroke redone");
        assert_eq!(tile_bytes(&editor), ferns, "and its tile");
    }

    /// A tile file under the cell's name that holds strokes (here one the document named until its entry was taken
    /// out) is never taken up and painted over: the stroke makes a new tile under a free name, and the old file
    /// keeps its bytes (a fix after its second review).
    #[test]
    fn a_tile_holding_strokes_is_not_taken_up_and_a_new_one_takes_a_free_name() {
        let dir = TestDir::new("foliage_free_name");
        let (mut editor, grove) = cooked(&dir);
        run(&mut editor, &dir, &format!("{OAKS}, SaveAll"));
        let folder = grove.foliage.parent().expect("a folder").to_owned();
        let (first, second) = (folder.join("grove.0.0.foliagetile"), folder.join("grove.0.0.2.foliagetile"));
        let painted = fs::read(&first).expect("saved");
        run(&mut editor, &dir, &format!(r#"RemoveEntry("strokes[0]"), {FERNS}"#));
        let tiles = tiles_of(&text_of(&editor));
        assert_eq!(tiles.len(), 1);
        assert_eq!(editor.documents().path(tiles[0].1), Some(second.as_path()), "a free name");
        run(&mut editor, &dir, "SaveAll");
        assert_eq!(fs::read(&first).expect("there"), painted, "the old tile's strokes kept");
        assert_ne!(fs::read(&second).expect("made"), edit::new_tile(GRID, CellCoord { x: 0, z: 0 }));
    }

    /// A stroke that would make more tiles than one stroke may is refused before any file is written (a fix
    /// after its second review).
    #[test]
    fn a_stroke_making_too_many_tiles_is_refused_before_any_is_written() {
        let dir = TestDir::new("foliage_too_many");
        let (mut editor, grove) = cooked(&dir);
        let wide = r#"FoliageStroke(kind: "fern", from: (-300.0, 0.0), to: (300.0, 0.0), radius: 200.0, density: 0)"#;
        let why = refused(&mut editor, wide);
        assert!(why.contains("more than 64 tiles"), "{why}");
        let folder = grove.foliage.parent().expect("a folder");
        let tiles = fs::read_dir(folder).expect("a folder").flatten();
        assert_eq!(tiles.filter(|file| file.path().to_string_lossy().ends_with(".foliagetile")).count(), 0);
    }

    /// Across the document and its tiles, history is one line (a fix after its review): a step taken after an undo
    /// drops what waited to be redone, in either order.
    #[test]
    fn a_new_step_drops_what_waited_across_the_document_and_its_tiles() {
        // A stroke into a named tile undone, then a rule's edit: redo has nothing.
        let dir = TestDir::new("foliage_line");
        let (mut editor, _grove) = cooked(&dir);
        run(&mut editor, &dir, OAKS);
        let oaks_out = tile_bytes(&editor);
        run(&mut editor, &dir, &format!("{FERNS}, Undo, {DENSITY}"));
        let edited = text_of(&editor);
        run(&mut editor, &dir, "Redo");
        assert_same(&text_of(&editor), &edited, "nothing to redo");
        assert_eq!(tile_bytes(&editor), oaks_out, "the dropped stroke stays undone");
        run(&mut editor, &dir, "Undo");
        assert!(text_of(&editor).contains("per_100m2: 20.0"), "the edit, newest, goes first");
        assert_eq!(tile_bytes(&editor), oaks_out);

        // A rule's edit undone, then a stroke into a named tile: redo has nothing, and after the stroke's undo,
        // redo brings the stroke back, not the edit.
        let dir = TestDir::new("foliage_line_mirror");
        let (mut editor, _grove) = cooked(&dir);
        run(&mut editor, &dir, OAKS);
        let named = text_of(&editor);
        run(&mut editor, &dir, &format!("{DENSITY}, Undo, {FERNS}"));
        let ferns_out = tile_bytes(&editor);
        run(&mut editor, &dir, "Redo");
        assert_same(&text_of(&editor), &named, "the edit isn't redone");
        run(&mut editor, &dir, "Undo, Redo");
        assert_same(&text_of(&editor), &named, "still not");
        assert_eq!(tile_bytes(&editor), ferns_out, "the stroke is");
    }

    #[test]
    fn foliage_follows_external_packs_after_a_failed_read_and_a_changed_cell() {
        let dir = TestDir::new("external_grove");
        let grove = Grove::new(&dir.0);
        let mut editor = on_the_grove(&grove);
        editor.poll(5.0);
        assert!(editor.foliage_preview().expect("foliage").is_err());
        let mut sets = grove.cook();
        editor.poll(10.0);
        let cell = |editor: &mut Editor| editor.foliage_preview().expect("foliage").expect("preview").cell;
        let old = cell(&mut editor);
        let generation = editor.viewport_frame().cooked;
        assert!(sets.remove(&old).is_some());
        grove.cook_with_sets(sets);
        editor.poll(15.0);
        assert_ne!(cell(&mut editor), old);
        assert!(editor.viewport_frame().cooked > generation);
        assert_eq!(cell(&mut editor), cell(&mut on_the_grove(&grove)));
        assert_eq!(editor.cooks_landed(), 0);
    }

    #[test]
    fn a_ramps_wearer_follows_an_externally_published_index() {
        use sapphire_assets::AssetId;
        use sapphire_document::identity::{sidecar_path, sidecar_text};
        use sapphire_editor::browse::INDEX_VERSION;
        use serde_json::json;

        let dir = TestDir::new("external_ramp");
        let grove = Grove::new(&dir.0);
        let id = |n| AssetId::from_bytes([n; 16]);
        let ramp = id(1);
        let path = dir.write("content/g/character.ramp.ron", CHARACTER_RAMP);
        fs::write(sidecar_path(&path), sidecar_text(ramp, None)).expect("a ramp ID");
        for mesh in [2, 3] {
            let path = dir
                .write(&format!("content/g/hero{mesh}.playable.ron"), &format!(r#"(mesh:"{}")"#, id(mesh)));
            fs::write(sidecar_path(&path), sidecar_text(id(mesh + 10), None)).expect("a playable ID");
        }
        let mut editor = on_the_grove(&grove);
        editor.run(Command::Open(path)).expect("ramp");
        editor.poll(5.0);
        assert!(editor.viewport_frame().look.is_none());
        for mesh in [2, 3] {
            let asset = id(mesh);
            let index = json!({
                "version": INDEX_VERSION,
                "assets": {
                    (ramp.to_string()): {
                        "kind": "texture", "source": "character.ramp.ron", "output": "r.ktx2",
                        "pack": "grove", "used_by": [asset]
                    },
                    (asset.to_string()): {
                        "kind": "mesh", "source": "hero.mesh", "output": "m.mesh",
                        "pack": "grove", "uses": [ramp]
                    }
                }
            });
            // Change the length too, even on a filesystem with coarse modification times.
            dir.write("loose/cook/index.json", &format!("{index}{}", " ".repeat(usize::from(mesh))));
            editor.poll(5.0 * f64::from(mesh));
            assert_eq!(editor.viewport_frame().look.expect("wearer").character, id(mesh + 10));
        }
    }

    /// The viewport's 3D preview (M6 G2c) is the cell the pane shows as the cook made it: the zone's pack,
    /// the cell's set read back from the packs byte for byte, and what the zone draws there; a picked cell is
    /// that cell's, and a stroke shows there once its cook lands, as the next cook's set. Its pixels, with
    /// real plants' meshes, are `viewport_stage.rs`'s
    /// `a_foliage_cell_shows_what_a_capture_of_its_field_does`.
    #[test]
    fn the_viewports_preview_is_the_cells_cooked_set_and_follows_a_stroke() {
        let dir = TestDir::new("foliage_preview");
        let grove = Grove::new(&dir.0);
        let before = grove.cook();
        let mut editor = on_the_grove(&grove);
        editor.cook_with(Box::new(StandIn(grove.clone())));
        let cell = CellCoord { x: -1, z: -1 };
        run(&mut editor, &dir, "OpenPane(Foliage), FoliageCell(Some((-1, -1)))");
        let shown = |editor: &mut Editor| {
            let preview = editor.foliage_preview().expect("a foliage document").expect("a preview");
            assert_eq!((preview.pack.as_str(), preview.cell), ("grove", cell));
            assert!(preview.laid.is_empty(), "the grove's zone draws nothing of its own");
            (preview.landed, preview.set.to_vec())
        };
        let (landed, set) = shown(&mut editor);
        assert!(set == before[&cell], "the cell's set as the cook made it");
        assert!(editor.viewport_frame().foliage.is_some(), "what the viewport is handed");

        // The ferns struck out across the cell: the preview moves once the save's cook lands.
        run(&mut editor, &dir, STEPS[1]);
        assert_eq!(shown(&mut editor), (landed, set.clone()), "not before the cook");
        run(&mut editor, &dir, "SaveAll");
        editor.finish_cooks();
        let cook = sapphire_editor::cooked::Cook::open(&grove.cook).expect("the cook");
        let cooked = cook.read(Grove::set_id(cell)).expect("reads").expect("its set").to_vec();
        let (moved, struck) = shown(&mut editor);
        assert!(moved > landed && struck == cooked && struck != set, "the next cook's set, with fewer ferns");

        // Another cell picked is that cell's.
        run(&mut editor, &dir, "FoliageCell(Some((0, -1)))");
        let other = editor.foliage_preview().expect("a foliage document").expect("a preview");
        assert_eq!(other.cell, CellCoord { x: 0, z: -1 });
    }

    /// The viewport's preview of a cell is what the zone's streamer places there (M6 G2c): the zone's own
    /// meshes, each at the transform the streamer gives it, and the cell's set, which put in a field of
    /// cells, as a stage's zone host puts it, holds the same chunks and plants. The grove's zone places one
    /// mesh instance in the cell.
    #[test]
    fn the_viewports_preview_is_what_the_zones_streamer_places_in_the_cell() {
        use sapphire_assets::{AssetBudgets, AssetId, AssetServer, Handle, MemoryPackSource};

        use super::foliage_cook::ZONE;
        use sapphire_math::Mat4;
        use sapphire_world::field::FieldCells;
        use sapphire_world::streaming::{
            CellHost, InCell, StreamBudget, StreamPace, StreamSettings, Streamer,
        };
        use sapphire_zone::{
            ArchivedCookedBeam, ArchivedCookedEffect, ArchivedCookedLight, ArchivedScatterSet, ScatterSet,
            Zone,
        };

        /// A stage's zone host, but for what it draws: the meshes it places, and each set put in a field of
        /// cells.
        #[derive(Default)]
        struct Host {
            meshes: Vec<(AssetId, Mat4, Option<InCell>)>,
            fields: BTreeMap<[i32; 2], FieldCells>,
        }
        impl CellHost for Host {
            type Placed = ();
            fn place_mesh(&mut self, mesh: AssetId, transform: Mat4, cell: Option<InCell>) {
                self.meshes.push((mesh, transform, cell));
            }
            fn place_light(&mut self, _: &ArchivedCookedLight, _: Option<&ArchivedCookedBeam>) {}
            fn place_effect(&mut self, _: &ArchivedCookedEffect) {}
            fn place_scatter(&mut self, coord: [i32; 2], set: &ArchivedScatterSet) {
                self.fields.entry(coord).or_default().place(coord, set, [0.0; 3]);
            }
            fn remove(&mut self, (): ()) {}
        }

        let dir = TestDir::new("foliage_preview_streamed");
        let cell = CellCoord { x: -1, z: -1 };
        let rock = AssetId::from_text("0f011a9e-0000-4000-8000-0000000000d1");
        let grove = Grove { instance: Some((rock, [-16.5, 0.0, -15.5])), ..Grove::new(&dir.0) };
        grove.cook();
        let mut editor = on_the_grove(&grove);
        run(&mut editor, &dir, "OpenPane(Foliage), FoliageCell(Some((-1, -1)))");
        let preview = editor.foliage_preview().expect("a foliage document").expect("a preview");
        let (laid, set) = (preview.laid.clone(), preview.set.clone());

        // The zone streamed with the stand at the origin, the focus on the cell: its meshes and its sets.
        let source = std::sync::Arc::new(MemoryPackSource::new());
        source.insert("grove", fs::read(grove.cook.join("grove.spack")).expect("the pack"));
        let mut server = AssetServer::new(source, AssetBudgets::UNLIMITED);
        server.mount_now("grove").expect("mounts");
        let zone: Handle<Zone> = server.load(ZONE).expect("the zone");
        server.finish(&zone, |_| Ok(())).expect("reads");
        let budget = StreamBudget {
            entities: 10_000,
            micros: u32::MAX,
            grass_chunks: u32::MAX,
            pace: StreamPace::Clock,
        };
        let settings = StreamSettings {
            activate: 40.0,
            load: 60.0,
            release: 80.0,
            budget,
            proxies: false,
            backdrop: true,
            far: true,
        };
        let mut streamer = Streamer::new(zone, settings);
        let mut host = Host::default();
        let start = Stopwatch::start();
        loop {
            server.update();
            server.upload(|_| Ok(()));
            streamer.update([-16.0, 0.0, -16.0], &mut server, &mut host);
            let stats = streamer.stats();
            if streamer.scanned() && stats.pending == 0 && stats.loading == 0 {
                assert_eq!(stats.failed, 0, "every place's meshes load");
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(60), "it stalled: {stats:?}");
            server.wait(Duration::from_millis(1));
        }
        // The zone's one mesh is the rock, in the cell.
        let streamed: Vec<_> = host.meshes.iter().map(|&(mesh, transform, _)| (mesh, transform)).collect();
        let previewed: Vec<_> = laid.iter().map(|laid| (laid.mesh, laid.transform)).collect();
        assert_eq!(previewed, streamed, "the cell's own meshes, as the streamer places them");
        assert!(previewed.iter().any(|&(mesh, _)| mesh == rock), "the instance: {previewed:?}");

        // The preview's set and the streamed one, each in a field of its own, flushed as a stage's host does.
        let counted = |field: &mut FieldCells| {
            field.flush(|_| {});
            field.stats()
        };
        let mut field = FieldCells::default();
        field.place([cell.x, cell.z], ScatterSet::read(&set).expect("a set"), [0.0; 3]);
        let streamed = counted(host.fields.get_mut(&[cell.x, cell.z]).expect("the cell's set streamed"));
        assert!(streamed.chunks > 0 && streamed.plants > 0, "{streamed:?}");
        assert_eq!(counted(&mut field), streamed, "the cell's chunks and plants");
    }

    /// The pane's plan after a scripted edit and its cook is the plan drawn from the set read back from the packs,
    /// byte for byte, and the same pixels a `--run … --capture` of the binary shows on the cook. The
    /// viewport's 3D preview is the set read back too (M6 G2c, above).
    #[test]
    fn the_foliage_plan_is_the_cooked_sets_and_the_captures() {
        let dir = TestDir::new("foliage_capture");
        let grove = Grove::new(&dir.0);
        grove.cook();
        let mut editor = on_the_grove(&grove);
        editor.cook_with(Box::new(StandIn(grove.clone())));
        for step in STEPS {
            run(&mut editor, &dir, step);
        }
        run(&mut editor, &dir, "SaveAll, OpenPane(Foliage), FoliageCell(Some((-1, -1)))");
        editor.finish_cooks();
        draw(&mut editor);
        let (shown, cell, _) =
            editor.foliage_plan().unwrap_or_else(|| panic!("{:?}", editor.foliage_trouble()));
        assert_eq!([cell.x, cell.z], [-1, -1]);
        let shown = shown.clone();
        assert!(shown == plan_of(&grove, cell, shown.size), "the pane's plan is the cooked set's");

        let script = grove.foliage.with_file_name(format!("view{SCRIPT_SUFFIX}"));
        fs::write(&script, "(version: 1, commands: [OpenPane(Foliage), FoliageCell(Some((-1, -1)))])")
            .expect("a script");
        let frame = dir.0.join("foliage.png");
        let output = Process::new(env!("CARGO_BIN_EXE_sapphire_editor"))
            .args(["grove.foliage.ron", "--run", &format!("view{SCRIPT_SUFFIX}"), "--capture"])
            .arg(&frame)
            .args(["--size", "1400x900", "--link", "127.0.0.1:9", "--content"])
            .arg(&grove.cook)
            .current_dir(grove.foliage.parent().expect("its folder"))
            .output()
            .expect("it runs");
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let decoder =
            png::Decoder::new(std::io::BufReader::new(fs::File::open(&frame).expect("the capture")));
        let mut reader = decoder.read_info().expect("a png");
        let mut buffer = vec![0; reader.output_buffer_size().expect("a size")];
        let info = reader.next_frame(&mut buffer).expect("its pixels");
        assert_eq!(info.color_type, png::ColorType::Rgba);
        let (width, height) = (info.width as usize, info.height as usize);
        let side = shown.size as usize;
        let row = |y: usize, x: usize| &buffer[(y * width + x) * 4..(y * width + x + side) * 4];
        let plan_row = |y: usize| &shown.rgba[y * side * 4..(y + 1) * side * 4];
        let found = (0..=height - side)
            .flat_map(|y| (0..=width - side).map(move |x| (x, y)))
            .find(|&(x, y)| (0..side).all(|line| row(y + line, x) == plan_row(line)));
        assert!(found.is_some(), "the capture shows the plan, pixel for pixel");
    }

    /// The grove cooked, a zone naming it beside it (and colliders, which a zone with foliage names; the brush
    /// stands on the zone's level), and an editor on them with the stand-in's cook, the zone open and current (M6
    /// T13b).
    fn zone_on_the_grove(dir: &TestDir) -> (Editor, Grove) {
        let grove = Grove::new(&dir.0);
        grove.cook();
        let zone = grove.root.join("g").join("grove.zone.ron");
        let text = format!(
            r#"(type: "sapphire::zone::ZoneDocument", version: 3, data: (grid: (cell_size: 32.0), foliage: Some("{}"), colliders: Some("0f011a9e-0000-4000-8000-0000000000c2")))"#,
            foliage_cook::FOLIAGE_ID
        );
        fs::write(&zone, text).expect("the zone");
        let sidecar = sapphire_document::identity::sidecar_text(foliage_cook::ZONE, None);
        fs::write(sapphire_document::identity::sidecar_path(&zone), sidecar).expect("its sidecar");
        let mut editor = on_the_grove(&grove);
        editor.cook_with(Box::new(StandIn(grove.clone())));
        run(&mut editor, dir, r#"Open("content/g/grove.zone.ron")"#);
        (editor, grove)
    }

    /// Every foliage tile the editor holds, by its file's name: two editors' trees compared.
    fn tiles_by_name(editor: &mut Editor) -> BTreeMap<String, Vec<u8>> {
        files(editor, &[])
            .into_iter()
            .filter(|(path, _)| path.extension().is_some_and(|e| e == "foliagetile"))
            .map(|(path, bytes)| (path.file_name().expect("a name").to_string_lossy().into_owned(), bytes))
            .collect()
    }

    /// A foliage document the author opened stays open, edits and all, when the zone naming it closes (M6 T13b):
    /// it's in the zone's family for the brush's strokes, not to close with it. The close names it.
    #[test]
    fn a_foliage_document_opened_by_hand_stays_open_when_its_zone_closes() {
        let dir = TestDir::new("foliage_brush_close");
        let (mut editor, _grove) = zone_on_the_grove(&dir);
        let foliage = sapphire_assets::AssetId::from_text(foliage_cook::FOLIAGE_ID);
        run(&mut editor, &dir, &format!(r#"Open("content/g/grove.foliage.ron"), {DENSITY}"#));
        let edited = text_of(&editor);
        run(&mut editor, &dir, r#"Open("content/g/grove.zone.ron")"#);
        let zone = editor.current().expect("the zone").id();
        run(&mut editor, &dir, "Close");
        assert!(editor.documents().any(zone).is_none(), "the zone closed");
        let document = editor.documents().any(foliage).expect("still open");
        assert_same(document.text(), &edited, "with its edits");

        // With the zone's own edits, the close asks, and names the foliage document, which stays with its edits.
        run(&mut editor, &dir, r#"Open("content/g/grove.zone.ron")"#);
        run(&mut editor, &dir, r#"SetProperty(path: "grid.cell_size", value: "16.0"), Close"#);
        let note = editor.closing_note().expect("a close that asks names what stays");
        assert!(note.contains("grove.foliage.ron"), "{note}");
        run(&mut editor, &dir, "CloseWithoutSaving");
        let document = editor.documents().any(foliage).expect("still open");
        assert_same(document.text(), &edited, "kept with its edits");
    }

    /// G7's strokes take the brush on the viewport (M6 T13b): a foliage brush's stroke over a zone writes the bytes
    /// its dabs' `FoliageStroke`s write, each from the last dab to its own, as one step the zone's undo takes back
    /// whole, and its end saves the document and its tiles and cooks them.
    #[test]
    fn a_foliage_brush_stroke_writes_the_bytes_its_foliage_strokes_do() {
        let dir = TestDir::new("foliage_brush");
        let (mut editor, grove) = zone_on_the_grove(&dir);
        let foliage = sapphire_assets::AssetId::from_text(foliage_cook::FOLIAGE_ID);
        let zone_text = text_of(&editor);
        let down = |x: f32| format!("from: ({x:?}, 50.0, 10.0), toward: (0.0, -1.0, 0.0)");
        run(
            &mut editor,
            &dir,
            &format!(
                r#"Brush(Some((paints: Foliage(kind: "fern", density: 0), radius: 6.0, strength: 1.0, falloff: 0.5))), BrushDown({}, pressure: 1.0), BrushTo({}, pressure: 1.0), BrushTo({}, pressure: 1.0), BrushTo({}, pressure: 1.0), BrushUp"#,
                down(4.0),
                down(7.0),
                down(7.5),
                down(12.0)
            ),
        );
        editor.finish_cooks();
        assert_eq!(editor.brush_stats().dabs, 3, "a dab every 1.5 m: {:?}", editor.brush_stats());
        assert_eq!(editor.cooks_landed(), 1, "its end cooked: {:?}", editor.notice());
        let stroked = tiles_by_name(&mut editor);
        assert!(!stroked.is_empty(), "the stroke made tiles");
        for (path, bytes) in files(&mut editor, &[]) {
            assert!(fs::read(&path).expect("saved") == bytes, "{} saved at the stroke's end", path.display());
        }

        let twin_dir = TestDir::new("foliage_brush_twin");
        let (mut twin, _) = cooked(&twin_dir);
        for (from, to) in [(4.0_f32, 4.0_f32), (4.0, 7.0), (7.0, 12.0)] {
            let stroke = format!(
                r#"FoliageStroke(kind: "fern", from: ({from:?}, 10.0), to: ({to:?}, 10.0), radius: 6.0, density: 0)"#
            );
            run(&mut twin, &twin_dir, &stroke);
        }
        assert!(stroked == tiles_by_name(&mut twin), "the brush's tiles are its strokes'");

        assert_same(&text_of(&editor), &zone_text, "the zone itself unchanged, and current");
        run(&mut editor, &dir, "Undo");
        let document = editor.documents().any(foliage).expect("open").text().to_owned();
        assert_same(&document, GROVE, "the zone's undo takes the whole stroke back");
        run(&mut editor, &dir, "Redo");
        assert!(tiles_by_name(&mut editor) == stroked, "and its redo makes it again");
        drop(grove);
    }
}

/// Terrain edits (M6 W14), in commands, with no window: a terrain of 2 × 2 cells whose tiles the writer makes, then
/// a raise, a paint and a hole across the cells' shared corner, each a step; every file's bytes through undo and
/// redo, the seams held after each, and what's saved a terrain a cook takes.
mod terrain {
    use std::collections::BTreeMap;

    use sapphire_assets::AssetId;
    use sapphire_zone::grid::{CellCoord, Grid};
    use sapphire_zone::terrain::{HeightRange, MAX_LAYERS, TerrainDocument, TileFile, check_seams, edit};

    use super::*;

    const ZONE_ID: &str = "7e44a1b0-0000-4000-8000-0000000000a1";
    const TERRAIN_ID: &str = "7e44a1b0-0000-4000-8000-0000000000a2";
    const LAYERS_ID: &str = "7e44a1b0-0000-4000-8000-0000000000a3";
    const GRID: Grid = Grid { cell_size: 4.0 };
    const RANGE: HeightRange = HeightRange { min: 0.0, max: 65.535 };

    /// The terrain, every tile still to write.
    fn terrain_text() -> String {
        format!(
            r#"(
    type: "sapphire::zone::TerrainDocument",
    version: 1,
    data: (
        spacing: 1.0,
        heights: (min: 0.0, max: 65.535),
        layers: "{LAYERS_ID}",
        cells: (min: (0, 0), max: (1, 1)),
        tiles: [],
    ),
)
"#
        )
    }

    /// A zone on 4 m cells naming the terrain, and the terrain, each with its sidecar, under `dir`'s `content/h/`,
    /// both open, the terrain current.
    fn hills(dir: &TestDir) -> (Editor, PathBuf) {
        let zone = dir.write(
            "content/h/hills.zone.ron",
            &format!(
                r#"(type: "sapphire::zone::ZoneDocument", version: 3, data: (grid: (cell_size: 4.0), terrain: Some("{TERRAIN_ID}")))"#
            ),
        );
        let terrain = dir.write("content/h/hills.terrain.ron", &terrain_text());
        // Three layers: a stroke or the writer naming a fourth is refused.
        let layer = |name: &str| {
            format!(
                r#"(name: "{name}", albedo: "7e44a1b0-0000-4000-8000-0000000000b1", normal: "7e44a1b0-0000-4000-8000-0000000000b2", tiling: 4.0)"#
            )
        };
        let layers = dir.write(
            "content/h/hills.terrainlayers.ron",
            &format!(
                r#"(type: "sapphire::zone::TerrainLayersDocument", version: 1, data: (layers: [{}, {}, {}]))"#,
                layer("grass"),
                layer("rock"),
                layer("sand")
            ),
        );
        for (path, id) in [(&zone, ZONE_ID), (&terrain, TERRAIN_ID), (&layers, LAYERS_ID)] {
            let sidecar = sapphire_document::identity::sidecar_text(AssetId::from_text(id), None);
            fs::write(sapphire_document::identity::sidecar_path(path), sidecar).expect("its sidecar");
        }
        let mut editor = editor(dir, None);
        editor.documents_mut().set_roots(vec![dir.0.join("content")]);
        editor.documents_mut().rescan().expect("a look");
        run(&mut editor, dir, r#"Open("content/h/hills.zone.ron"), Open("content/h/hills.terrain.ron")"#);
        (editor, terrain)
    }

    /// The steps: the tiles written at 2 m, a raise, a paint and a hole about the four cells' shared corner.
    const STEPS: [&str; 4] = [
        "TerrainTiles(height: 2.0, layer: 0)",
        "TerrainEdit(edit: Raise(1.5), centre: (4.0, 4.0), radius: 2.5, strength: 1.0, falloff: 0.5)",
        "TerrainEdit(edit: Paint(2), centre: (3.0, 4.5), radius: 2.0, strength: 0.75, falloff: 0.5)",
        "TerrainEdit(edit: Hole(true), centre: (4.0, 4.0), radius: 1.2, strength: 1.0, falloff: 0.0)",
    ];

    fn fresh() -> Vec<u8> {
        edit::new_tile(GRID, RANGE, 2.0, 0).expect("a tile")
    }

    /// Every file the editor holds, as bytes: the terrain's text and each tile's, a tile of `tiles` that isn't open
    /// yet as the writer makes it.
    fn files(editor: &Editor, tiles: &[PathBuf]) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut files = BTreeMap::new();
        let documents = editor.documents();
        for id in documents.ids() {
            let path = documents.path(id).expect("a file").to_owned();
            let bytes = match documents.binary(id) {
                Some(binary) => binary.bytes().to_vec(),
                None => documents.any(id).expect("open").text().as_bytes().to_vec(),
            };
            files.insert(path, bytes);
        }
        for tile in tiles {
            files.entry(tile.clone()).or_insert_with(fresh);
        }
        files
    }

    /// The cell of a tile by its file's name, `hills.<x>.<z>.tile`.
    fn cell_of(path: &Path) -> CellCoord {
        let name = path.file_name().and_then(|name| name.to_str()).expect("a name");
        let parts: Vec<&str> = name.split('.').collect();
        CellCoord { x: parts[1].parse().expect("x"), z: parts[2].parse().expect("z") }
    }

    /// The tiles among `files`, read, by cell.
    fn tiles_in(files: &BTreeMap<PathBuf, Vec<u8>>) -> BTreeMap<CellCoord, TileFile> {
        files
            .iter()
            .filter(|(path, _)| path.extension().is_some_and(|e| e == "tile"))
            .map(|(path, bytes)| (cell_of(path), TileFile::read(bytes).expect("a tile")))
            .collect()
    }

    #[test]
    fn a_cancelled_step_leaves_terrain_tiles_for_a_matching_retry() {
        let dir = TestDir::new("cancel_tiles");
        let (mut editor, terrain) = hills(&dir);
        let script = dir.write(
            "cancel.edit.luau",
            &format!(
                r#"editor.step("tiles", function()
    editor.run("{}")
    error("stop here")
end)"#,
                STEPS[0]
            ),
        );
        let why = editor.run_luau(&script).expect_err("cancelled");
        assert!(why.contains("stop here"), "{why}");
        assert_same(&text_of(&editor), &terrain_text(), "cancelled");
        assert!(terrain.with_file_name("hills.0.0.tile").is_file());
        refused(&mut editor, "TerrainTiles(height: 1.0, layer: 0)");
        run(&mut editor, &dir, STEPS[0]);
        assert_ne!(text_of(&editor), terrain_text());
    }

    #[test]
    fn play_reports_a_changed_tile_until_saved() {
        use sapphire_editor::play::{Snapshot, fight_documents};

        let dir = TestDir::new("play_tiles");
        let (mut editor, _) = hills(&dir);
        run(&mut editor, &dir, &format!("{}, SaveAll", STEPS[0]));
        run(
            &mut editor,
            &dir,
            "TerrainEdit(edit: Raise(1.0), centre: (2.0, 2.0), radius: 1.0, strength: 1.0, falloff: 0.5)",
        );
        let snapshot = |editor: &Editor| {
            Snapshot::take(editor.documents(), None, fight_documents(None).expect("fight")).expect("play")
        };
        assert_eq!(snapshot(&editor).not_played(), ["hills.0.0.tile"]);
        run(&mut editor, &dir, "Save");
        assert!(snapshot(&editor).not_played().is_empty());
    }

    #[test]
    fn a_recording_opens_the_terrain_and_a_conflict_is_settled_by_tile_id() {
        let dir = TestDir::new("terrain_conflict");
        let (mut first, terrain) = hills(&dir);
        run(&mut first, &dir, &format!("{}, SaveAll", STEPS[0]));
        first.record_to(dir.0.join("session.commands.ron"));
        let mut second = editor(&dir, None);
        second.run_script(first.recorded().expect("a script")).expect("replay without tile Opens");
        assert_eq!(second.current().expect("terrain").path(), terrain);
        let raise =
            "TerrainEdit(edit: Raise(1.0), centre: (2.0, 2.0), radius: 1.0, strength: 1.0, falloff: 0.5)";
        run(&mut first, &dir, raise);
        let id = first.documents().dirty()[0];
        let path = first.documents().path(id).expect("tile").to_owned();
        let mine = first.documents().binary(id).expect("tile").bytes().to_vec();
        run(&mut second, &dir, &format!("{}, Save", raise.replace("Raise(1.0)", "Raise(2.0)")));
        let disk = fs::read(&path).expect("written");
        assert_ne!(disk, mine);
        refused(&mut first, "Save");
        first.run(Command::TakeTile(id)).expect("take the other tile");
        assert_eq!(first.documents().binary(id).expect("open").bytes(), disk);
        assert!(!first.documents().is_dirty(id));
        run(&mut first, &dir, "Undo");
        assert_eq!(first.documents().binary(id).expect("open").bytes(), mine);
        assert_eq!(fs::read(path).expect("disk"), disk);
    }

    #[test]
    fn a_scripted_terrain_edit_round_trips_every_files_bytes_and_holds_its_seams() {
        let dir = TestDir::new("terrain_round_trip");
        let (mut editor, terrain) = hills(&dir);
        let mut seen = vec![files(&editor, &[])];
        for step in STEPS {
            run(&mut editor, &dir, step);
            seen.push(files(&editor, &[]));
        }
        let end = seen.last().expect("the end").clone();
        let tiles: Vec<PathBuf> =
            end.keys().filter(|path| path.extension().is_some_and(|e| e == "tile")).cloned().collect();
        assert_eq!(tiles.len(), 4, "a tile a cell: {tiles:?}");
        let seen: Vec<_> = seen
            .into_iter()
            .map(|mut files| {
                for tile in &tiles {
                    files.entry(tile.clone()).or_insert_with(fresh);
                }
                files
            })
            .collect();
        for (at, files) in seen.iter().enumerate() {
            let tiles = tiles_in(files);
            check_seams(tiles.iter().map(|(cell, tile)| (*cell, tile)))
                .unwrap_or_else(|error| panic!("after step {at}: {error}"));
            if at > 0 {
                assert!(seen[at - 1] != *files, "step {at} changed something");
            }
        }
        // The raise and the hole each reached all four tiles: the corner is each one's.
        let corner = [((0, 0), (4, 4)), ((1, 0), (0, 4)), ((0, 1), (4, 0)), ((1, 1), (0, 0))];
        let last = tiles_in(&end);
        let at = |(x, z): (i32, i32), (i, j): (u32, u32)| last[&CellCoord { x, z }].height(i, j);
        assert!(corner.iter().all(|&(cell, sample)| at(cell, sample) == 3500), "raised 1.5 m from 2 m");
        for ((x, z), (i, j)) in [((0, 0), (3, 3)), ((1, 0), (0, 3)), ((0, 1), (3, 0)), ((1, 1), (0, 0))] {
            assert!(last[&CellCoord { x, z }].control(i, j).hole, "cell ({x}, {z})'s square by the corner");
        }

        for at in (0..STEPS.len()).rev() {
            run(&mut editor, &dir, "Undo");
            assert!(files(&editor, &tiles) == seen[at], "undone to {at}: every file's bytes");
        }
        for (at, expected) in seen.iter().enumerate().skip(1) {
            run(&mut editor, &dir, "Redo");
            assert!(files(&editor, &tiles) == *expected, "redone to {at}: every file's bytes");
        }

        run(&mut editor, &dir, "SaveAll");
        for (path, bytes) in &end {
            assert!(&fs::read(path).expect("saved") == bytes, "{} saved as held", path.display());
        }
        // What's saved is a whole terrain, each tile a cook's.
        let saved = TerrainDocument::from_ron(&file(&terrain)).expect("every cell has its tile");
        assert_eq!(saved.tiles.len(), 4);
        for tile in last.values() {
            tile.check(5, GRID.cell_size, MAX_LAYERS).expect("a cook takes it");
        }
    }

    #[test]
    fn the_tile_writer_and_a_stroke_refuse_what_cant_be_and_change_nothing() {
        let dir = TestDir::new("terrain_refusals");
        let (mut editor, _) = hills(&dir);
        let stroke = |edit: &str, radius: &str| {
            format!(
                "TerrainEdit(edit: {edit}, centre: (1.0, 1.0), radius: {radius}, strength: 1.0, falloff: 0.0)"
            )
        };
        let why = refused(&mut editor, &stroke("Raise(1.0)", "1.0"));
        assert!(why.contains("write them first"), "{why}");
        let why = refused(&mut editor, "TerrainTiles(height: 70.0, layer: 0)");
        assert!(why.contains("`height`"), "{why}");
        let why = refused(&mut editor, "TerrainTiles(height: 1.0, layer: 9)");
        assert!(why.contains("`layer`"), "{why}");
        let why = refused(&mut editor, "TerrainTiles(height: 1.0, layer: 3)");
        assert!(why.contains("`layer`") && why.contains("has 3"), "past the terrain's own table: {why}");
        assert_same(&text_of(&editor), &terrain_text(), "refused");
        run(&mut editor, &dir, "TerrainTiles(height: 1.0, layer: 0)");
        let why = refused(&mut editor, "TerrainTiles(height: 1.0, layer: 0)");
        assert!(why.contains("every cell"), "{why}");
        let why = refused(&mut editor, &stroke("Smooth", "0.0"));
        assert!(why.contains("`brush.radius`"), "{why}");
        let why = refused(&mut editor, &stroke("Flatten(80.0)", "1.0"));
        assert!(why.contains("`edit`"), "{why}");
        let why = refused(&mut editor, &stroke("Paint(5)", "1.0"));
        assert!(why.contains("`edit`") && why.contains("has 3"), "past the terrain's own table: {why}");
        // Undone, the tiles stay on disk, new, and the writer takes them up again.
        let written = text_of(&editor);
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), &terrain_text(), "undone");
        run(&mut editor, &dir, "TerrainTiles(height: 1.0, layer: 0)");
        assert_same(&text_of(&editor), &written, "the same tiles named again");
    }

    /// A terrain widened by a row of cells beside sculpted, painted, tinted and grassed ground: the writer's new
    /// tiles take their neighbours' edges and corners, so the seams hold and a cook takes every tile.
    #[test]
    fn tiles_written_beside_sculpted_ones_meet_their_edges() {
        let dir = TestDir::new("terrain_widened");
        let (mut editor, _) = hills(&dir);
        run(&mut editor, &dir, STEPS[0]);
        // The +X edge, x = 8 m, shaped every way a stroke can.
        for edit in ["Raise(3.0)", "Paint(1)", "Tint((40, 90, 160))", "Cover(density: 120, layer: 1)"] {
            run(
                &mut editor,
                &dir,
                &format!(
                    "TerrainEdit(edit: {edit}, centre: (8.0, 4.0), radius: 3.0, strength: 1.0, falloff: 0.5)"
                ),
            );
        }
        run(&mut editor, &dir, r#"SetProperty(path: "cells.max[0]", value: "2")"#);
        run(&mut editor, &dir, "TerrainTiles(height: 2.0, layer: 0)");
        let tiles = tiles_in(&files(&editor, &[]));
        assert_eq!(tiles.len(), 6, "a tile a cell");
        check_seams(tiles.iter().map(|(cell, tile)| (*cell, tile)))
            .expect("the new tiles meet the sculpted edge");
        for tile in tiles.values() {
            tile.check(5, GRID.cell_size, 3).expect("a cook takes it");
        }
        assert_eq!(tiles[&CellCoord { x: 2, z: 0 }].height(0, 4), 5000, "the raise's centre, its edge's");
        TerrainDocument::from_ron(&text_of(&editor)).expect("every cell has its tile");
    }

    /// The writer looks at every cell's place before it makes any file: a leftover whose neighbour was stroked
    /// since, or a sidecar with no tile, refuses the run with no new file for a cell that had none.
    #[test]
    fn a_refused_tile_writer_leaves_no_new_file() {
        let dir = TestDir::new("terrain_writer_refused");
        let (mut editor, terrain) = hills(&dir);
        let tile = |x: i32, z: i32| terrain.with_file_name(format!("hills.{x}.{z}.tile"));
        let sidecar = |x: i32, z: i32| sapphire_document::identity::sidecar_path(&tile(x, z));
        // A sidecar left where a tile isn't: refused before any tile is made.
        fs::write(
            sidecar(1, 1),
            sapphire_document::identity::sidecar_text(
                AssetId::from_text("7e44a1b0-0000-4000-8000-0000000000c1"),
                None,
            ),
        )
        .expect("a sidecar");
        let why = refused(&mut editor, "TerrainTiles(height: 1.0, layer: 0)");
        assert!(why.contains("has a sidecar but no tile"), "{why}");
        for (x, z) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            assert!(!tile(x, z).exists(), "no tile made at ({x}, {z})");
        }
        fs::remove_file(sidecar(1, 1)).expect("gone");
        // Widened, written, undone: the new column's files stay. A stroke on (1, 1)'s +X edge since, and (2, 0)'s
        // file gone: run again, (2, 1)'s leftover no longer matches, and (2, 0) isn't made.
        run(&mut editor, &dir, "TerrainTiles(height: 1.0, layer: 0)");
        run(&mut editor, &dir, r#"SetProperty(path: "cells.max[0]", value: "2")"#);
        run(&mut editor, &dir, "TerrainTiles(height: 1.0, layer: 0)");
        run(&mut editor, &dir, "Undo");
        assert!(tile(2, 0).exists() && tile(2, 1).exists(), "undo leaves the new files");
        run(
            &mut editor,
            &dir,
            "TerrainEdit(edit: Raise(2.0), centre: (8.0, 7.0), radius: 1.5, strength: 1.0, falloff: 0.0)",
        );
        fs::remove_file(tile(2, 0)).expect("gone");
        fs::remove_file(sidecar(2, 0)).expect("gone");
        let before = text_of(&editor);
        let why = refused(&mut editor, "TerrainTiles(height: 1.0, layer: 0)");
        assert!(why.contains("neighbours as they were"), "{why}");
        assert!(!tile(2, 0).exists() && !sidecar(2, 0).exists(), "no new file for the cell that had none");
        assert_same(&text_of(&editor), &before, "the terrain unchanged");
    }

    /// A ray straight down onto `(x, z)` from high over the hills, as the brush's commands carry one.
    fn down(x: f32, z: f32) -> String {
        format!("from: ({x:?}, 50.0, {z:?}), toward: (0.0, -1.0, 0.0)")
    }

    /// The tiles among `files`, by their files' names: two editors' trees compared.
    fn by_name(files: &BTreeMap<PathBuf, Vec<u8>>) -> BTreeMap<String, Vec<u8>> {
        files
            .iter()
            .filter(|(path, _)| path.extension().is_some_and(|e| e == "tile"))
            .map(|(path, bytes)| {
                (path.file_name().expect("a name").to_string_lossy().into_owned(), bytes.clone())
            })
            .collect()
    }

    /// What a cook of the saved tiles reads, each time the editor asks for one: the terrain's field as the pipeline's
    /// cook makes it (`CookedTerrainField::of_tiles`), from the files.
    #[derive(Debug)]
    struct FieldCook {
        dir: PathBuf,
        cooked: std::sync::Arc<std::sync::Mutex<Vec<sapphire_zone::terrain::CookedTerrainField>>>,
    }

    impl sapphire_editor::cook::Runner for FieldCook {
        fn reads(&self, _: &Path) -> bool {
            true
        }

        fn start(
            &mut self,
            _: bool,
        ) -> Result<Option<Box<dyn sapphire_editor::cook::Running>>, sapphire_editor::cook::CookRefusal>
        {
            let mut tiles = BTreeMap::new();
            for entry in fs::read_dir(&self.dir).expect("the terrain's folder") {
                let path = entry.expect("an entry").path();
                if path.extension().is_some_and(|e| e == "tile") {
                    tiles.insert(
                        cell_of(&path),
                        TileFile::read(&fs::read(&path).expect("a tile")).expect("reads"),
                    );
                }
            }
            let side = tiles.values().next().expect("tiles").side;
            let field = sapphire_zone::terrain::CookedTerrainField::of_tiles(
                side,
                RANGE,
                tiles.iter().map(|(c, t)| (*c, t)),
            );
            self.cooked.lock().expect("held").push(field);
            Ok(Some(Box::new(FieldCooked)))
        }
    }

    #[derive(Debug)]
    struct FieldCooked;

    impl sapphire_editor::cook::Running for FieldCooked {
        fn finish(&mut self, _: bool) -> Option<sapphire_editor::cook::CookResult> {
            Some(Ok(sapphire_editor::cook::Cooked { packs: vec!["hills".to_owned()], files: Vec::new() }))
        }
    }

    /// A stroke of the brush on the zone's viewport (M6 T13b) writes the bytes its dabs' `TerrainEdit`s write: a dab
    /// where it starts, one each time the point has gone a quarter of the radius, a pen's pressure scaling one; the
    /// whole stroke, across the four cells' shared corner, is one step the zone's undo takes back whole and its redo
    /// makes again; and its end saves the tiles and asks for one cook, whose field holds the raise.
    #[test]
    fn a_brush_stroke_is_its_dabs_terrain_edits_as_one_step_saved_and_cooked_at_its_end() {
        let dir = TestDir::new("terrain_brush");
        let (mut editor, terrain) = hills(&dir);
        let cooked = std::sync::Arc::default();
        let folder = terrain.parent().expect("its folder").to_owned();
        editor.cook_with(Box::new(FieldCook { dir: folder, cooked: std::sync::Arc::clone(&cooked) }));
        run(&mut editor, &dir, STEPS[0]);
        run(&mut editor, &dir, "SaveAll");
        editor.finish_cooks();
        let written = files(&editor, &[]);
        let twin_dir = TestDir::new("terrain_brush_twin");
        let (mut twin, _) = hills(&twin_dir);
        run(&mut twin, &twin_dir, STEPS[0]);

        let brush = "Brush(Some((paints: Terrain(Raise(1.0)), radius: 2.0, strength: 0.8, falloff: 0.5)))";
        run(&mut editor, &dir, &format!(r#"Open("content/h/hills.zone.ron"), {brush}"#));
        let zone_text = text_of(&editor);
        // Each command's dabs and reads: the first look reads the four cells, and each later one only the tiles the
        // dab before it wrote.
        let mut before = editor.brush_stats();
        let mut written_by_the_last = None;
        for (command, at, dabs) in [
            ("BrushDown", (1.0, 4.0), 1),
            ("BrushTo", (1.2, 4.0), 0),
            ("BrushTo", (3.0, 4.0), 1),
            ("BrushTo", (4.0, 4.0), 1),
        ] {
            let pressure = if at.0 == 3.0 { 0.5 } else { 1.0 };
            run(&mut editor, &dir, &format!("{command}({}, pressure: {pressure:?})", down(at.0, at.1)));
            let now = editor.brush_stats();
            assert_eq!(now.dabs - before.dabs, dabs, "{command} at {at:?}: {now:?}");
            let read = written_by_the_last.unwrap_or(4);
            assert_eq!(
                now.cells_read - before.cells_read,
                read,
                "{command} at {at:?} read again what was written"
            );
            written_by_the_last = Some(now.tiles_written - before.tiles_written);
            before = now;
        }
        let stats = editor.brush_stats();
        assert_eq!((stats.dabs, stats.most_dabs_a_command), (3, 1), "a dab at most a command: {stats:?}");
        assert_eq!(stats.most_tiles_a_dab, 4, "the corner's dab wrote all four tiles: {stats:?}");
        assert_eq!(cooked.lock().expect("held").len(), 1, "no dab cooks");
        run(&mut editor, &dir, "BrushUp");
        editor.finish_cooks();
        assert_eq!(editor.brush_stats().strokes, 1);
        for (centre, strength) in [("(1.0, 4.0)", "0.8"), ("(3.0, 4.0)", "0.4"), ("(4.0, 4.0)", "0.8")] {
            let edit = format!(
                "TerrainEdit(edit: Raise(1.0), centre: {centre}, radius: 2.0, strength: {strength}, falloff: 0.5)"
            );
            run(&mut twin, &twin_dir, &edit);
        }
        let stroked = files(&editor, &[]);
        assert!(by_name(&stroked) == by_name(&files(&twin, &[])), "the stroke's tiles are its dabs' edits'");
        assert!(by_name(&stroked) != by_name(&written), "the stroke changed them");
        for (path, bytes) in &stroked {
            assert!(&fs::read(path).expect("saved") == bytes, "{} saved at the stroke's end", path.display());
        }
        // The cook its end asked for reads the raise: at the four cells' corner and along the stroke, the heights
        // the editor's tiles hold, over the 2 m the tiles were written at.
        let fields = cooked.lock().expect("held").clone();
        assert_eq!(fields.len(), 2, "one cook for the tiles, one for the stroke");
        let held = tiles_in(&stroked);
        let held = sapphire_zone::terrain::CookedTerrainField::of_tiles(
            held.values().next().expect("tiles").side,
            RANGE,
            held.iter().map(|(cell, tile)| (*cell, tile)),
        );
        for (x, z) in [(4.0, 4.0), (1.0, 4.0), (3.0, 4.5), (6.0, 3.0)] {
            let raised = fields[1].height_at(x, z).expect("on the terrain");
            assert!((fields[0].height_at(x, z).expect("on it") - 2.0).abs() < 1e-3, "written at 2 m");
            assert_eq!(raised.to_bits(), held.height_at(x, z).expect("held").to_bits(), "at ({x}, {z})");
        }
        assert!(fields[1].height_at(4.0, 4.0).expect("on it") > 2.5, "raised at the corner");

        assert_same(&text_of(&editor), &zone_text, "the zone itself unchanged");
        run(&mut editor, &dir, "Undo");
        assert!(
            by_name(&files(&editor, &[])) == by_name(&written),
            "the zone's undo takes the whole stroke back"
        );
        assert_same(&text_of(&editor), &zone_text, "from the zone, still current");
        run(&mut editor, &dir, "Redo");
        assert!(by_name(&files(&editor, &[])) == by_name(&stroked), "and its redo makes it again");
    }

    /// A release dabs where the stroke last went if that's half the spacing on from its last dab, so a stroke reaches
    /// its release and a tap that jitters is one dab (M6 T13b); a cancel (Escape) takes back what the stroke wrote,
    /// and only that, and saves nothing.
    #[test]
    fn a_release_dabs_where_the_stroke_went_and_a_cancel_takes_it_back() {
        let dir = TestDir::new("terrain_brush_release");
        let (mut editor, _) = hills(&dir);
        run(&mut editor, &dir, &format!("{}, SaveAll", STEPS[0]));
        let written = files(&editor, &[]);
        let twin_dir = TestDir::new("terrain_brush_release_twin");
        let (mut twin, _) = hills(&twin_dir);
        run(&mut twin, &twin_dir, STEPS[0]);
        let brush = "Brush(Some((paints: Terrain(Lower(0.5)), radius: 2.0, strength: 1.0, falloff: 0.5)))";
        run(&mut editor, &dir, &format!(r#"Open("content/h/hills.zone.ron"), {brush}"#));

        // A cancel: the dabs taken back with no step, and nothing saved.
        let stroke = format!(
            "BrushDown({}, pressure: 1.0), BrushTo({}, pressure: 1.0)",
            down(3.0, 3.0),
            down(5.0, 3.0)
        );
        run(&mut editor, &dir, &format!("{stroke}, BrushCancel"));
        assert_eq!(editor.brush_stats().dabs, 2);
        assert!(by_name(&files(&editor, &[])) == by_name(&written), "the cancel took the dabs back");
        for (path, bytes) in &written {
            assert!(&fs::read(path).expect("there") == bytes, "{} not saved", path.display());
        }
        let why = refused(&mut editor, "BrushCancel");
        assert!(why.contains("no stroke"), "{why}");

        // A cancel of a stroke that changed nothing (off the terrain) leaves an earlier step standing.
        let earlier =
            "TerrainEdit(edit: Raise(1.0), centre: (2.0, 2.0), radius: 1.0, strength: 1.0, falloff: 0.5)";
        run(&mut editor, &dir, earlier);
        run(&mut twin, &twin_dir, earlier);
        let raised = files(&editor, &[]);
        let stroke = format!(
            "BrushDown({}, pressure: 1.0), BrushTo({}, pressure: 1.0), BrushCancel",
            down(-20.0, -20.0),
            down(-17.0, -20.0)
        );
        run(&mut editor, &dir, &stroke);
        assert_eq!(editor.brush_stats().dabs, 4, "two dabs off the terrain, which wrote nothing");
        assert!(by_name(&files(&editor, &[])) == by_name(&raised), "the earlier step stands");
        assert!(by_name(&raised) != by_name(&written), "and it raised the ground");

        // A release under half the spacing (the spacing 0.5 m, its half 0.25 m) on from the last dab is no dab: a
        // tap that jitters is one dab.
        let tap = format!(
            "BrushDown({}, pressure: 1.0), BrushTo({}, pressure: 1.0), BrushUp",
            down(3.0, 3.0),
            down(3.2, 3.0)
        );
        run(&mut editor, &dir, &tap);
        assert_eq!(editor.brush_stats().dabs, 5, "the press's alone");
        // At half the spacing or more, it dabs there: the stroke reaches its release.
        let stroke = format!(
            "BrushDown({}, pressure: 1.0), BrushTo({}, pressure: 1.0), BrushUp",
            down(3.0, 3.0),
            down(3.4, 3.0)
        );
        run(&mut editor, &dir, &stroke);
        assert_eq!(editor.brush_stats().dabs, 7, "the press's and the release's");
        for centre in ["(3.0, 3.0)", "(3.0, 3.0)", "(3.4, 3.0)"] {
            let edit = format!(
                "TerrainEdit(edit: Lower(0.5), centre: {centre}, radius: 2.0, strength: 1.0, falloff: 0.5)"
            );
            run(&mut twin, &twin_dir, &edit);
        }
        assert!(by_name(&files(&editor, &[])) == by_name(&files(&twin, &[])), "a dab at the release");
    }

    /// A script's passes between a stroke's commands hold the button, so the stroke stays one step (M6 T13b); and a
    /// cancel takes back only its own stroke, so an earlier undo's redo stands.
    #[test]
    fn passes_mid_stroke_keep_it_one_step_and_a_cancel_keeps_the_redo() {
        let dir = TestDir::new("terrain_brush_passes");
        let (mut editor, _) = hills(&dir);
        run(&mut editor, &dir, &format!("{}, SaveAll", STEPS[0]));
        let brush = "Brush(Some((paints: Terrain(Lower(0.5)), radius: 2.0, strength: 1.0, falloff: 0.5)))";
        run(&mut editor, &dir, &format!(r#"Open("content/h/hills.zone.ron"), {brush}"#));
        let before = files(&editor, &[]);
        let pass = "Idle(passes: 1, width: 64, height: 64)";
        let stroke = format!(
            "BrushDown({}, pressure: 1.0), {pass}, BrushTo({}, pressure: 1.0), {pass}, \
             BrushTo({}, pressure: 1.0), {pass}, BrushUp",
            down(3.0, 3.0),
            down(4.0, 3.0),
            down(5.0, 3.0)
        );
        run(&mut editor, &dir, &stroke);
        assert_eq!(editor.brush_stats().dabs, 3);
        let stroked = files(&editor, &[]);
        assert!(by_name(&stroked) != by_name(&before), "the stroke lowered the ground");
        run(&mut editor, &dir, "Undo");
        assert!(by_name(&files(&editor, &[])) == by_name(&before), "one undo takes the whole stroke back");

        // The redo of that undo stands through a cancelled stroke that wrote the ground.
        let cancelled = format!(
            "BrushDown({}, pressure: 1.0), BrushTo({}, pressure: 1.0), BrushCancel",
            down(3.0, 6.0),
            down(5.0, 6.0)
        );
        run(&mut editor, &dir, &cancelled);
        assert_eq!(editor.brush_stats().dabs, 5, "the cancelled stroke dabbed");
        assert!(by_name(&files(&editor, &[])) == by_name(&before), "and was taken back");
        // The cancelled stroke (at z = 6) writes other bytes than the first (at z = 3), so only the first stroke's own
        // redo makes `stroked` again.
        run(&mut editor, &dir, "Redo");
        assert!(by_name(&files(&editor, &[])) == by_name(&stroked), "the redo makes the first stroke again");
    }

    /// The brush refuses what it can't paint: a hole or navigation brush under half strength (W14's note: it would
    /// set no square's bit), numbers no brush has, a stroke with no brush up, and a brush off a zone.
    #[test]
    fn the_brush_refuses_what_it_cant_paint() {
        let dir = TestDir::new("terrain_brush_refusals");
        let (mut editor, _) = hills(&dir);
        let why = refused(
            &mut editor,
            "Brush(Some((paints: Terrain(Raise(1.0)), radius: 2.0, strength: 1.0, falloff: 0.5)))",
        );
        assert!(why.contains("zone"), "the terrain's current, not a zone: {why}");
        run(&mut editor, &dir, r#"Open("content/h/hills.zone.ron")"#);
        let why = refused(&mut editor, &format!("BrushDown({}, pressure: 1.0)", down(1.0, 1.0)));
        assert!(why.contains("isn't up"), "{why}");
        for (paints, strength) in [("Hole(true)", "0.4"), ("Navigation(false)", "0.49")] {
            let command = format!(
                "Brush(Some((paints: Terrain({paints}), radius: 2.0, strength: {strength}, falloff: 0.0)))"
            );
            let why = refused(&mut editor, &command);
            assert!(why.contains("`brush.strength`"), "{paints}: {why}");
        }
        let why = refused(
            &mut editor,
            "Brush(Some((paints: Terrain(Smooth), radius: 300.0, strength: 1.0, falloff: 0.0)))",
        );
        assert!(why.contains("`brush.radius`"), "{why}");
        let why = refused(
            &mut editor,
            "Brush(Some((paints: Terrain(Flatten(90.0)), radius: 2.0, strength: 1.0, falloff: 0.0)))",
        );
        assert!(why.contains("`edit`"), "{why}");
        assert_eq!(editor.brush(), None, "nothing taken up");
        run(
            &mut editor,
            &dir,
            "Brush(Some((paints: Terrain(Hole(true)), radius: 2.0, strength: 0.5, falloff: 0.0)))",
        );
        assert!(editor.brush().is_some(), "half strength is enough");
        run(&mut editor, &dir, "Brush(None)");
        assert_eq!(editor.brush(), None, "put down");
    }
}

/// The effects pane's schema-5 terms (M6 N12), by the commands its widgets send, on a copy of the shipped library:
/// each edit one step of undo, the library reading by its own check after each, undo giving back the bytes
/// before it, and what the library refuses refused in its words with the text as it was.
mod effects_v5 {
    use sapphire_vfx::{EffectLibrary, EventTrigger, Force, Light, Sim, Source, Stepping};

    use super::*;

    /// The shipped hit spark's sparks: a burst on the CPU, with no forces, ground or events.
    const SPARKS: &str = "effects[0].emitters[2]";
    /// The shipped dust's puff: lit, on the CPU, with nothing that needs a particle's state.
    const PUFF: &str = "effects[2].emitters[0]";

    /// An editor on a copy of the shipped library.
    fn on_the_library(dir: &TestDir) -> Editor {
        let path = dir.write("fx/default_effects.ron", EFFECTS);
        editor(dir, Some(&path))
    }

    /// Runs each of `steps`, each one step of undo: after each the library reads, and is handed back; then each
    /// undo, from the last, gives back the bytes before it, to the library as shipped.
    #[track_caller]
    fn one_step_each(editor: &mut Editor, dir: &TestDir, steps: &[&str]) -> Vec<EffectLibrary> {
        let mut texts = vec![text_of(editor)];
        let mut read = Vec::new();
        for step in steps {
            run(editor, dir, step);
            let text = text_of(editor);
            assert_ne!(&text, texts.last().expect("one"), "{step} changed nothing: {:?}", editor.notice());
            read.push(EffectLibrary::from_ron(&text).unwrap_or_else(|error| panic!("{step}: {error}")));
            texts.push(text);
        }
        for (step, before) in steps.iter().zip(&texts).rev() {
            run(editor, dir, "Undo");
            assert_same(&text_of(editor), before, &format!("an undo of {step}"));
        }
        assert_same(&text_of(editor), EFFECTS, "the library as shipped");
        read
    }

    /// The emitter at `effect` and `emitter` of a library.
    fn emitter(library: &EffectLibrary, effect: usize, emitter: usize) -> &sapphire_vfx::EmitterDesc {
        &library.effects()[effect].emitters[emitter]
    }

    /// A refused command leaves the text as it was, and says why in the library's words.
    #[track_caller]
    fn refused_as_was(editor: &mut Editor, command: &str, words: &str) {
        let was = text_of(editor);
        let why = refused(editor, command);
        assert!(why.contains(words), "{command}: {why}");
        assert_same(&text_of(editor), &was, command);
    }

    /// Forces added (a noise, then a speed limit, the whole list written as the pane writes it), one's number
    /// dragged, the two reordered, one's octaves picked and the other taken out; a seventh, and a noise of no
    /// cells a meter, refused by the library.
    #[test]
    fn a_force_is_added_edited_reordered_and_removed_each_one_step() {
        let dir = TestDir::new("effects_forces");
        let mut editor = on_the_library(&dir);
        let noise = "Noise(strength: 1.0, frequency: 1.0, octaves: 1, drift: 0.0)";
        let limit = "LimitSpeed(max: 4.0)";
        let read = one_step_each(
            &mut editor,
            &dir,
            &[
                &format!(r#"SetProperty(path: "{SPARKS}.forces", value: "[{noise}]")"#),
                &format!(r#"SetProperty(path: "{SPARKS}.forces", value: "[{noise}, {limit}]")"#),
                &format!(
                    r#"Begin("edit a layer's strength"),
                    SetProperty(path: "{SPARKS}.forces[0].strength", value: "2.5"),
                    SetProperty(path: "{SPARKS}.forces[0].strength", value: "3.0"), End"#
                ),
                &format!(
                    r#"SetProperty(path: "{SPARKS}.forces",
                    value: "[{limit}, Noise(strength: 3.0, frequency: 1.0, octaves: 1, drift: 0.0)]")"#
                ),
                &format!(r#"SetProperty(path: "{SPARKS}.forces[1].octaves", value: "2")"#),
                &format!(r#"RemoveEntry("{SPARKS}.forces[0]")"#),
            ],
        );
        let forces = |at: usize| emitter(&read[at], 0, 2).forces.clone();
        assert_eq!(forces(0), [Force::Noise { strength: 1.0, frequency: 1.0, octaves: 1, drift: 0.0 }]);
        assert_eq!(forces(1).len(), 2);
        assert!(matches!(forces(2)[0], Force::Noise { strength: 3.0, .. }), "{:?}", forces(2));
        assert_eq!(forces(3)[0], Force::LimitSpeed { max: 4.0 }, "reordered");
        assert_eq!(forces(5), [Force::Noise { strength: 3.0, frequency: 1.0, octaves: 2, drift: 0.0 }]);

        let seven = [limit; 7].join(", ");
        let forces = |list: &str| format!(r#"SetProperty(path: "{SPARKS}.forces", value: "[{list}]")"#);
        refused_as_was(&mut editor, &forces(&seven), "at most 6");
        let still = "Noise(strength: 1.0, frequency: 0.0, octaves: 1, drift: 0.0)";
        refused_as_was(&mut editor, &forces(still), "`frequency` must be above 0");
    }

    /// A ground turned on (blank: dead on landing, sliding), its bounce dragged and its friction typed, its end on
    /// landing ticked, and turned off; a ground on a stateless emitter refused.
    #[test]
    fn a_ground_is_turned_on_edited_and_off_each_one_step() {
        let dir = TestDir::new("effects_ground");
        let mut editor = on_the_library(&dir);
        let read = one_step_each(
            &mut editor,
            &dir,
            &[
                &format!(r#"SetOption(path: "{SPARKS}.collide", on: true)"#),
                &format!(
                    r#"Begin("edit a layer's bounce"),
                    SetProperty(path: "{SPARKS}.collide?.bounce", value: "0.4"), End"#
                ),
                &format!(r#"SetProperty(path: "{SPARKS}.collide?.friction", value: "0.3")"#),
                &format!(r#"SetProperty(path: "{SPARKS}.collide?.dies", value: "true")"#),
                &format!(r#"SetOption(path: "{SPARKS}.collide", on: false)"#),
            ],
        );
        let ground = |at: usize| emitter(&read[at], 0, 2).collide;
        assert_eq!(ground(0), Some(sapphire_vfx::Ground::default()));
        assert_eq!(
            ground(3),
            Some(sapphire_vfx::Ground { bounce: 0.4, friction: 0.3, dies: true, fade: 0.0 })
        );
        assert_eq!(ground(4), None);
        // The shipped motes are stateless: the library refuses them a ground.
        let shipped = EffectLibrary::default_effects();
        let motes =
            shipped.effects().iter().position(|effect| effect.name == "drift_motes").expect("shipped");
        refused_as_was(
            &mut editor,
            &format!(r#"SetOption(path: "effects[{motes}].emitters[0].collide", on: true)"#),
            "a stateless emitter can't meet the ground",
        );
    }

    /// A light cast (M6 N13), its intensity dragged, its radius typed, its curve over life given a key, and turned
    /// off; a light too bright, one reaching too far and one on a stateless emitter refused in the library's words.
    #[test]
    fn a_light_is_cast_edited_and_turned_off_each_one_step() {
        let dir = TestDir::new("effects_light");
        let mut editor = on_the_library(&dir);
        let light = "Some((color: (1.0, 0.6, 0.3), intensity: 4.0, radius: 4.0))";
        let read = one_step_each(
            &mut editor,
            &dir,
            &[
                &format!(r#"SetProperty(path: "{SPARKS}.point_light", value: "{light}")"#),
                &format!(
                    r#"Begin("edit a layer's light intensity"),
                    SetProperty(path: "{SPARKS}.point_light?.intensity", value: "5.0"),
                    SetProperty(path: "{SPARKS}.point_light?.intensity", value: "6.5"), End"#
                ),
                &format!(r#"SetProperty(path: "{SPARKS}.point_light?.radius", value: "3.0")"#),
                &format!(
                    r#"SetProperty(path: "{SPARKS}.point_light?.over_life", value: "[(0.0, 1.0), (1.0, 0.0)]")"#
                ),
                &format!(r#"SetOption(path: "{SPARKS}.point_light", on: false)"#),
            ],
        );
        let light = |at: usize| emitter(&read[at], 0, 2).point_light.clone();
        assert_eq!(light(0).map(|light| light.intensity), Some(4.0));
        let edited = light(3).expect("cast");
        assert_eq!((edited.intensity, edited.radius), (6.5, 3.0));
        assert_eq!(edited.over_life.0, [(0.0, 1.0), (1.0, 0.0)]);
        assert_eq!(light(4), None);
        let cast = |value: &str| format!(r#"SetProperty(path: "{SPARKS}.point_light", value: "{value}")"#);
        refused_as_was(
            &mut editor,
            &cast("Some((color: (1.0, 1.0, 1.0), intensity: 65.0, radius: 4.0))"),
            "a light's intensity must be 0 to 64",
        );
        refused_as_was(
            &mut editor,
            &cast("Some((color: (1.0, 1.0, 1.0), intensity: 4.0, radius: 20.0))"),
            "a light's radius must be above 0 and at most 16",
        );
        let shipped = EffectLibrary::default_effects();
        let motes =
            shipped.effects().iter().position(|effect| effect.name == "drift_motes").expect("shipped");
        refused_as_was(
            &mut editor,
            &format!(
                r#"SetProperty(path: "effects[{motes}].emitters[0].point_light",
                value: "Some((color: (1.0, 1.0, 1.0), intensity: 1.0, radius: 1.0))")"#
            ),
            "a stateless emitter's particles cast no light",
        );
    }

    /// A bend turned on (M6 N13), its way picked and turned off, a step each; a bend too strong and one on a
    /// stateless emitter refused in the library's words (the lit emitter's refusal is the library's test).
    #[test]
    fn a_bend_is_turned_on_picked_and_off_each_one_step() {
        let dir = TestDir::new("effects_bend");
        let mut editor = on_the_library(&dir);
        let render = |value: &str| format!(r#"SetProperty(path: "{SPARKS}.render", value: "{value}")"#);
        let read = one_step_each(
            &mut editor,
            &dir,
            &[
                &render("Bend((bend: Shimmer, strength: [(0.0, 0.006)]))"),
                &render("Bend((bend: Outward, strength: [(0.0, 0.006)]))"),
                &render("Sprite"),
            ],
        );
        let bend = |at: usize| match &emitter(&read[at], 0, 2).render {
            sapphire_vfx::Render::Bend(distortion) => Some(distortion.bend),
            _ => None,
        };
        assert_eq!(bend(0), Some(sapphire_vfx::Bend::Shimmer));
        assert_eq!(bend(1), Some(sapphire_vfx::Bend::Outward));
        assert_eq!(bend(2), None);
        refused_as_was(
            &mut editor,
            &render("Bend((bend: Shimmer, strength: [(0.0, 0.2)]))"),
            "a bend's `strength` must be 0 to 0.1 of the frame's height",
        );
        let shipped = EffectLibrary::default_effects();
        let motes =
            shipped.effects().iter().position(|effect| effect.name == "drift_motes").expect("shipped");
        refused_as_was(
            &mut editor,
            &format!(
                r#"SetProperty(path: "effects[{motes}].emitters[0].render",
                value: "Bend((bend: Shimmer, strength: [(0.0, 0.006)]))")"#
            ),
            "a stateless emitter draws quads, never bends",
        );
    }

    /// An event added (the sparks' deaths firing the motes, as the pane writes the list), its share dragged, its
    /// trigger picked, its sub-emitter picked, and taken out; a collision with no ground, an emitter the effect
    /// hasn't and an event on its own emitter refused.
    #[test]
    fn an_event_is_added_edited_and_removed_each_one_step() {
        let dir = TestDir::new("effects_events");
        let mut editor = on_the_library(&dir);
        let event = |on: &str, sub: &str| {
            format!(
                r#"SetProperty(path: "{SPARKS}.events", value: "[(on: {on}, emitter: \"{sub}\", inherit: 0.0)]")"#
            )
        };
        let read = one_step_each(
            &mut editor,
            &dir,
            &[
                &event("Death", "motes"),
                &format!(
                    r#"Begin("edit a layer's event 1 inherits"),
                    SetProperty(path: "{SPARKS}.events[0].inherit", value: "0.25"), End"#
                ),
                &format!(r#"PickVariant(path: "{SPARKS}.events[0].on", variant: "Birth")"#),
                &format!(r#"SetProperty(path: "{SPARKS}.events[0].emitter", value: "\"core\"")"#),
                &format!(r#"RemoveEntry("{SPARKS}.events[0]")"#),
            ],
        );
        let events = |at: usize| emitter(&read[at], 0, 2).events.clone();
        assert_eq!((events(0)[0].on, events(0)[0].emitter.as_str()), (EventTrigger::Death, "motes"));
        assert_eq!(events(1)[0].inherit, 0.25);
        assert_eq!(events(2)[0].on, EventTrigger::Birth);
        assert_eq!(events(3)[0].emitter, "core");
        assert!(events(4).is_empty());
        refused_as_was(&mut editor, &event("Collide", "motes"), "needs a ground");
        refused_as_was(&mut editor, &event("Death", "embers"), "events");
        refused_as_was(&mut editor, &event("Death", "sparks"), "events");
    }

    /// A painted sheet picked by its source's ID (N4a's smoke puff), and its shape again.
    #[test]
    fn a_sheet_is_picked_and_taken_off_each_one_step() {
        let dir = TestDir::new("effects_sheet");
        let mut editor = on_the_library(&dir);
        let puff = "9a7b0e25-8891-4931-a16a-f9fc723da1d9";
        let read = one_step_each(
            &mut editor,
            &dir,
            &[
                &format!(r#"SetProperty(path: "{PUFF}.sheet", value: "Some(\"{puff}\")")"#),
                &format!(r#"SetOption(path: "{PUFF}.sheet", on: false)"#),
            ],
        );
        assert_eq!(emitter(&read[0], 2, 0).sheet, Some(sapphire_assets::AssetId::from_text(puff)));
        assert_eq!(emitter(&read[1], 2, 0).sheet, None);
    }

    /// The dust's puff moved to the stateless path, given a wrap box whose half height is dragged, born on a ring
    /// whose radius is typed, its box taken off and back on the CPU; banded light and a step refused while it's
    /// stateless, and the CPU refused while it wraps.
    #[test]
    fn a_stateless_emitter_is_made_wrapped_and_unmade_each_one_step() {
        let dir = TestDir::new("effects_stateless");
        let mut editor = on_the_library(&dir);
        run(&mut editor, &dir, &format!(r#"PickVariant(path: "{PUFF}.sim", variant: "Stateless")"#));
        refused_as_was(
            &mut editor,
            &format!(r#"PickVariant(path: "{PUFF}.light", variant: "Banded")"#),
            "a stateless emitter takes no banded light",
        );
        refused_as_was(
            &mut editor,
            &format!(r#"SetProperty(path: "{PUFF}.step", value: "Some(Twos)")"#),
            "a stateless emitter can't step its look",
        );
        run(
            &mut editor,
            &dir,
            &format!(r#"SetProperty(path: "{PUFF}.wrap", value: "Some((2.0, 2.0, 2.0))")"#),
        );
        refused_as_was(
            &mut editor,
            &format!(r#"PickVariant(path: "{PUFF}.sim", variant: "Cpu")"#),
            "only a stateless emitter wraps",
        );
        run(&mut editor, &dir, "Undo, Undo");
        assert_same(&text_of(&editor), EFFECTS, "two steps");
        let read = one_step_each(
            &mut editor,
            &dir,
            &[
                &format!(r#"PickVariant(path: "{PUFF}.sim", variant: "Stateless")"#),
                &format!(r#"SetProperty(path: "{PUFF}.wrap", value: "Some((2.0, 2.0, 2.0))")"#),
                &format!(
                    r#"Begin("edit a layer's wrap, half y"), SetProperty(path: "{PUFF}.wrap?[1]", value: "1.25"),
                    End"#
                ),
                &format!(r#"PickVariant(path: "{PUFF}.source", variant: "Ring")"#),
                &format!(r#"SetProperty(path: "{PUFF}.source.radius", value: "0.6")"#),
                &format!(r#"SetOption(path: "{PUFF}.wrap", on: false)"#),
                &format!(r#"PickVariant(path: "{PUFF}.sim", variant: "Cpu")"#),
            ],
        );
        let puff = |at: usize| emitter(&read[at], 2, 0);
        assert!(puff(0).stateless().is_some(), "the closed form reads it");
        assert_eq!(puff(2).wrap, Some([2.0, 1.25, 2.0]));
        assert_eq!(puff(4).source, Source::Ring { radius: 0.6, width: 0.0 });
        assert_eq!((puff(5).sim, puff(5).wrap), (Sim::Stateless, None));
        assert_eq!(puff(6).sim, Sim::Cpu);
    }

    /// A step on twos, banded light, a step on threes, every frame again and the light as shipped, each one step.
    #[test]
    fn a_step_and_banded_light_are_picked_each_one_step() {
        let dir = TestDir::new("effects_step");
        let mut editor = on_the_library(&dir);
        let read = one_step_each(
            &mut editor,
            &dir,
            &[
                &format!(r#"SetProperty(path: "{PUFF}.step", value: "Some(Twos)")"#),
                &format!(r#"PickVariant(path: "{PUFF}.light", variant: "Banded")"#),
                &format!(r#"SetProperty(path: "{PUFF}.step", value: "Some(Threes)")"#),
                &format!(r#"SetOption(path: "{PUFF}.step", on: false)"#),
                &format!(r#"PickVariant(path: "{PUFF}.light", variant: "Lit")"#),
            ],
        );
        let puff = |at: usize| emitter(&read[at], 2, 0);
        assert_eq!(puff(0).step, Some(Stepping::Twos));
        assert_eq!((puff(1).light, puff(2).step), (Light::Banded, Some(Stepping::Threes)));
        assert_eq!((puff(3).step, puff(4).light), (None, Light::Lit));
        // The pick moves what the library declares: one banded emitter more, then as shipped (the presets' own
        // banded quads, M6 N11, keep the library banded throughout).
        let banded = |library: &EffectLibrary| {
            let emitters = library.effects().iter().flat_map(|effect| &effect.emitters);
            emitters.filter(|emitter| emitter.light == Light::Banded).count()
        };
        assert_eq!(banded(&read[1]), banded(&read[0]) + 1);
        assert_eq!(banded(&read[4]), banded(&read[0]));
        assert!(read[1].has_banded());
    }
}

/// The water pane's twins (M6 H7): a walk that edits a river's point, a lake's height, the lake's probe and its
/// material's wave, each one step, undoes and redoes them all to the same bytes, saves the documents byte-identical
/// to their hand-written twins and cooks, after which the pane marks the river as that cook read it; a wave past the
/// bound is the material's problem, in the wave model's words; and the views go through the renderer's cvar by name.
mod water {
    use std::collections::BTreeMap;

    use sapphire_editor::water::{RiverMark, RiverMarks};
    use sapphire_math::Vec3;
    use sapphire_render::DebugView;
    use sapphire_render::debug_view::DEBUG_VIEW;
    use sapphire_zone::{WaterShape, ZoneDocument};

    use super::water_cook::{self, MATERIAL, Shore, ZONE};
    use super::*;

    /// The pond's probe as the walk places it, after the bank's: the probe the cook places for the pond at 0.5 m (at
    /// (14, 2.5, 14), its box the pond's grown by its 1 m shore margin and the probe's 8 m reach, 4 m under it and
    /// 16 m over) moved to (16, 3, 14), its box with it.
    const PROBE: &str = r#", (name: "pond probe", position: (16.0, 3.0, 14.0), parallax: (min: (3.0, -3.0, 1.0), max: (29.0, 17.0, 27.0)))"#;
    /// The end of the bank's probe, the zone's first, as written.
    const BANK: &str = "max: (8.0, 12.0, 8.0)))";
    /// The pond's material, which the probe's name follows.
    const POND_MATERIAL: &str = "material: Some(\"5a7e0000-0000-4000-8000-0000000000b2\"),\n";

    /// Every open document's text, by its file.
    fn texts(editor: &Editor) -> BTreeMap<PathBuf, String> {
        let documents = editor.documents();
        let mut texts = BTreeMap::new();
        for id in documents.ids() {
            let text = documents.any(id).expect("open").text().to_owned();
            texts.insert(documents.path(id).expect("a file").to_owned(), text);
        }
        texts
    }

    #[test]
    fn a_scripted_water_edit_round_trips_saves_its_twins_and_marks_the_cooked_river() {
        let dir = TestDir::new("water_walk");
        let shore = Shore::new(&dir.0);
        let mut editor = water_cook::editor(&shore);
        run(&mut editor, &dir, "OpenPane(Water), ShowRivers(true)");
        let unread = editor.river_marks().expect("on").expect_err("no cook yet");
        assert!(unread.contains("no packs"), "{unread}");
        let zone = shore.zone.display().to_string();
        let material = shore.material.display().to_string();
        let steps = [
            format!(r#"Open({zone:?})"#),
            r#"SetProperty(path: "water[\"brook\"].shape.points[1].at[1]", value: "5.5")"#.to_owned(),
            r#"SetProperty(path: "water[\"pond\"].shape.height", value: "0.5")"#.to_owned(),
            r#"PlaceWaterProbe(body: "pond", at: (16.0, 3.0, 14.0))"#.to_owned(),
            format!(r#"Open({material:?})"#),
            r#"Begin("turn a wave"), SetProperty(path: "waves.gerstner[0].direction[0]", value: "0.0"), SetProperty(path: "waves.gerstner[0].direction[1]", value: "1.0"), End"#.to_owned(),
            r#"SetProperty(path: "waves.gerstner[0].amplitude", value: "0.25")"#.to_owned(),
        ];
        let mut seen = vec![texts(&editor)];
        for step in &steps {
            run(&mut editor, &dir, step);
            seen.push(texts(&editor));
        }
        let end = seen.last().expect("the end").clone();
        // The hand-written twins.
        let zone_twin = ZONE
            .replacen("(at: (-4.0, 6.0, 0.0)", "(at: (-4.0, 5.5, 0.0)", 1)
            .replacen("height: 0.0),\n", "height: 0.5),\n", 1)
            .replacen(BANK, &format!("{BANK}{PROBE}"), 1)
            .replacen(
                POND_MATERIAL,
                &format!("{POND_MATERIAL}                probe: Some(\"pond probe\"),\n"),
                1,
            );
        let material_twin = MATERIAL.replacen(
            "direction: (1.0, 0.0), wavelength: 8.0, amplitude: 0.1",
            "direction: (0.0, 1.0), wavelength: 8.0, amplitude: 0.25",
            1,
        );
        assert_same(&end[&shore.zone], &zone_twin, "the zone");
        assert_same(&end[&shore.material], &material_twin, "the material");
        assert!(editor.water_problems().is_empty(), "{:?}", editor.water_problems());
        // Undone a step at a time, each document by its own history, to every state it was in; and redone.
        for at in (5..=6).rev() {
            run(&mut editor, &dir, "Undo");
            assert!(texts(&editor) == seen[at], "undone to {at}");
        }
        run(&mut editor, &dir, &format!(r#"Open({zone:?})"#));
        for at in (1..=3).rev() {
            run(&mut editor, &dir, "Undo");
            let text = &texts(&editor)[&shore.zone];
            assert_same(text, &seen[at][&shore.zone], &format!("the zone undone to {at}"));
        }
        assert_same(&texts(&editor)[&shore.zone], ZONE, "the zone as written");
        for (at, state) in seen.iter().enumerate().take(5).skip(2) {
            run(&mut editor, &dir, "Redo");
            let text = &texts(&editor)[&shore.zone];
            assert_same(text, &state[&shore.zone], &format!("the zone redone to {at}"));
        }
        run(&mut editor, &dir, &format!(r#"Open({material:?}), Redo, Redo"#));
        assert!(texts(&editor) == end, "every step redone");

        run(&mut editor, &dir, "SaveAll");
        editor.finish_cooks();
        assert_eq!(editor.cooks_landed(), 1, "{:?}", editor.notice());
        assert_same(&file(&shore.zone), &zone_twin, "the zone saved");
        assert_same(&file(&shore.material), &material_twin, "the material saved");
        // The cook read the river as saved, and the pane marks what it read once the editor has looked at the new
        // packs (a poll, every frame's) and the marks are asked for again (the viewport's, each frame it draws the
        // zone; here the toggle's, which reads at once).
        run(&mut editor, &dir, &format!(r#"Open({zone:?})"#));
        editor.poll(100.0);
        run(&mut editor, &dir, "ShowRivers(true)");
        let marks = editor.river_marks().expect("on").unwrap_or_else(|why| panic!("{why}"));
        let saved = ZoneDocument::from_ron(&zone_twin).expect("it reads");
        let brook = saved.water.iter().find(|body| body.name == "brook").expect("the brook");
        let WaterShape::River { points } = &brook.shape else { panic!("a river") };
        let at: Vec<Vec3> = points.iter().map(|point| Vec3::from(point.at)).collect();
        let expected = RiverMarks { rivers: vec![RiverMark::of("brook", at, &water_cook::reading(points))] };
        assert!(*marks == expected, "{marks:?}");
        let river = &marks.rivers[0];
        assert_eq!((river.stretches.len(), river.falls.len(), river.sites.len()), (3, 1, 2));
        assert_eq!(river.falls[0].lip, [-4.0, 5.5, 0.0], "the point as edited");
        assert_eq!(river.shapes().len(), 3 * 2 + 3 + 2, "two marks a stretch, three a fall, one a site");
        run(&mut editor, &dir, "ShowRivers(false)");
        assert!(editor.river_marks().is_none(), "off, let go");
    }

    /// A wave past the wave model's bound is the material's problem, by its field, in the model's words; back
    /// under it, none.
    #[test]
    fn a_wave_past_its_bound_is_the_materials_problem() {
        let dir = TestDir::new("water_wave_bound");
        let shore = Shore::new(&dir.0);
        let mut editor = water_cook::editor(&shore);
        run(&mut editor, &dir, &format!("Open({:?})", shore.material.display().to_string()));
        assert!(editor.water_problems().is_empty());
        run(&mut editor, &dir, r#"SetProperty(path: "waves.gerstner[0].amplitude", value: "0.9")"#);
        let problems = editor.water_problems();
        assert!(
            problems
                .iter()
                .any(|problem| problem.contains("waves.gerstner[0]") && problem.contains("amplitude")),
            "{problems:?}"
        );
        run(&mut editor, &dir, "Undo");
        assert!(editor.water_problems().is_empty());
        assert_same(&text_of(&editor), MATERIAL, "one step");
    }

    /// Sets the renderer's debug view back to off when dropped, an assertion's unwinding too: the cvar is the
    /// process's, and every stage in it reads the view each frame.
    struct ViewOff;

    impl Drop for ViewOff {
        fn drop(&mut self) {
            // Off is always a view; a panic here, while unwinding, would abort the run.
            let _ = DEBUG_VIEW.set(DebugView::Off);
        }
    }

    /// The views by name through the renderer's cvar, which the viewport's stage reads each frame as a capture's
    /// `--debug-view` sets it; any other view is refused.
    #[test]
    fn the_water_views_go_through_the_cvar_by_name() {
        let _off = ViewOff;
        let dir = TestDir::new("water_views");
        let mut editor = editor(&dir, None);
        for (name, view) in [
            ("water-depth", DebugView::WaterDepth),
            ("water-shore", DebugView::WaterShore),
            ("water-flow", DebugView::WaterFlow),
            ("off", DebugView::Off),
        ] {
            run(&mut editor, &dir, &format!("WaterView({name:?})"));
            assert_eq!(DEBUG_VIEW.get(), view, "{name}");
        }
        let why = refused(&mut editor, r#"WaterView("wireframe")"#);
        assert!(why.contains("no water view `wireframe`"), "{why}");
        assert_eq!(DEBUG_VIEW.get(), DebugView::Off);
    }

    #[test]
    fn a_water_probe_keeps_the_exact_body_name_in_both_paths() {
        use sapphire_document::walk;

        let dir = TestDir::new("water_name");
        let shore = Shore::new(&dir.0);
        let text = ZONE.replace("brook", r"po\nd");
        fs::write(&shore.zone, &text).expect("written");
        let mut editor = water_cook::editor(&shore);
        let place = r#"PlaceWaterProbe(body: "po\nd", at: (14.0, 3.0, 14.0))"#;
        run(&mut editor, &dir, place);
        let edited = text_of(&editor);
        let zone = ZoneDocument::from_ron(&edited).expect("a zone");
        assert_eq!(zone.water[0].probe, None);
        assert_eq!(zone.water[1].probe.as_deref(), Some("po\nd probe"));
        assert_eq!(zone.reflections[1].name, "po\nd probe");
        // Property paths escape a newline for display and restore it when resolving the key.
        let printed = editor.selection()[0].path.to_string();
        assert_eq!(printed, r#"reflections["po\nd probe"]"#);
        let path = printed.parse().expect("the printed selection parses");
        let selected = walk::get(&zone, &path).expect("the selected probe");
        assert_eq!(walk::name_of(selected), Some("po\nd probe"));
        assert!(refused(&mut editor, place).contains("already"));
        assert_eq!(text_of(&editor), edited);
        run(&mut editor, &dir, "Undo");
        assert_eq!(text_of(&editor), text);
    }

    /// A body that names a probe, and one the zone hasn't, are refused one of their own, saying why.
    #[test]
    fn a_probe_is_placed_only_for_a_body_the_cook_places_one_for() {
        let dir = TestDir::new("water_probe");
        let shore = Shore::new(&dir.0);
        let mut editor = water_cook::editor(&shore);
        run(&mut editor, &dir, r#"PlaceWaterProbe(body: "pond", at: (14.0, 3.0, 14.0))"#);
        let why = refused(&mut editor, r#"PlaceWaterProbe(body: "pond", at: (14.0, 3.0, 14.0))"#);
        assert!(why.contains("already"), "{why}");
        let why = refused(&mut editor, r#"PlaceWaterProbe(body: "lagoon", at: (14.0, 3.0, 14.0))"#);
        assert!(why.contains("no water body `lagoon`"), "{why}");
        run(&mut editor, &dir, "Undo");
        assert_same(&text_of(&editor), ZONE, "one step");
    }
}
