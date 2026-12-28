//! The journal against a kill (M6 T3): an editor in a child process, with no window, edits three documents,
//! saves none of them, and is killed in the middle of a drag. A new editor offers every text it hadn't saved,
//! unchanged, and the one whose file someone saved meanwhile as a conflict. No source is written by any of it.
//!
//! The child is this test binary run again on [`child_edits_then_waits_to_be_killed`] alone, which does nothing
//! unless the variable [`CHILD`] names its folder.
//!
//! The rest hold what a window's frames write (once a frame at most, a typed value on the frame it lands) and
//! what an entry is taken back as (its own text's kind, wherever its file went).

use std::path::{Path, PathBuf};
use std::process::{Command as Process, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::Duration;
use std::{env, fs};

use egui::{Key, Modifiers, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{By, Queryable};
use sapphire_assets::cue::Cue;
use sapphire_document::{Journal, JournalEntry};
use sapphire_editor::commands::{Command, Script};
use sapphire_editor::{Editor, Options};
use sapphire_time::Stopwatch;

mod foliage_cook;

const PLAYER: &str = include_str!("../../../content/combat/player/player.moves.ron");
const WALL: &str = include_str!("../../../content/samples/environment/wall.material.ron");
const MIST: &str = include_str!("../../../content/samples/environment/mist.material.ron");
const WARRIOR: &str = include_str!("../../../content/combat/enemy/warrior.moves.ron");
const SLICE: &str = include_str!("../../../crates/sapphire_moves/test_content/slice.moves.ron");
const CUE: &str = include_str!("../../../content/audio/hit_heavy.cue.ron");

/// Names the child's folder, and says it's the child.
const CHILD: &str = "SAPPHIRE_EDITOR_JOURNAL_CHILD";
/// The documents, by their names in the folder.
const NAMES: [&str; 3] = ["warrior.moves.ron", "hit_heavy.cue.ron", "slice.moves.ron"];
/// What the child does: a drag ended on the warrior, a number set on the cue, and a drag held on the slice.
const EDITS: &str = r#"(version: 1, commands: [
    Begin("drag a window"), SetWindow(entry: (mv: 0, track: Hitboxes, index: 0), from: 4, to: 9), End,
    Open("hit_heavy.cue.ron"), SetProperty(path: "volume_db[0]", value: "-6.0"),
    Open("slice.moves.ron"), Begin("drag a window"),
    SetWindow(entry: (mv: 0, track: Hitboxes, index: 0), from: 5, to: 9),
    SetWindow(entry: (mv: 0, track: Hitboxes, index: 0), from: 5, to: 10),
])"#;
/// How long the child waits to be killed before it gives up on its parent.
const CHILD_WAITS: Duration = Duration::from_secs(120);

struct TestDir(PathBuf);

impl TestDir {
    fn new(name: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir =
            env::temp_dir().join(format!("sapphire_editor_journal_{name}_{}_{unique}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("a temp dir");
        Self(dir)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// An editor as `--run` starts one, on `file` if there's one, keeping its journal in the folder's `journal`.
fn editor(dir: &Path, file: Option<PathBuf>) -> Editor {
    let mut editor = Editor::new(Options {
        file,
        content: Some(dir.join("no cook here")),
        link: Some("127.0.0.1:9".parse().expect("an address")),
        pipeline: None,
        game: None,
    });
    editor.keep_journal_at(&dir.join("journal"));
    assert!(editor.journal().is_some(), "{:?}", editor.notice());
    editor
}

/// The child: runs [`EDITS`], writes what each document holds to `expected/`, then `ready`, and waits.
#[test]
fn child_edits_then_waits_to_be_killed() {
    let Some(dir) = env::var_os(CHILD).map(PathBuf::from) else { return };
    let mut editor = editor(&dir, Some(dir.join(NAMES[0])));
    let script_path = dir.join("edits.commands.ron");
    fs::write(&script_path, EDITS).expect("the script");
    let script = Script::read(&script_path).expect("reads");
    editor.run_script(&script).expect("runs");
    assert!(editor.current().expect("the slice").in_gesture(), "killed mid-gesture");
    let expected = dir.join("expected");
    fs::create_dir_all(&expected).expect("a folder");
    for id in editor.documents().ids() {
        let documents = editor.documents();
        let name = documents.path(id).and_then(Path::file_name).expect("a name");
        fs::write(expected.join(name), documents.any(id).expect("open").text()).expect("written");
    }
    fs::write(dir.join("ready"), b"").expect("ready");
    let waiting = Stopwatch::start();
    while waiting.elapsed() < CHILD_WAITS {
        std::thread::sleep(Duration::from_millis(50));
    }
    std::process::exit(3);
}

/// The parent: kills the child mid-gesture, then takes back what it kept.
#[test]
fn an_editor_killed_mid_gesture_loses_no_unsaved_text() {
    let dir = TestDir::new("killed");
    let originals = [WARRIOR, CUE, SLICE];
    for (name, text) in NAMES.iter().zip(originals) {
        fs::write(dir.0.join(name), text).expect("a document");
    }
    let mut child = Process::new(env::current_exe().expect("this test"))
        .args(["child_edits_then_waits_to_be_killed", "--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD, &dir.0)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the child starts");
    let waiting = Stopwatch::start();
    while !dir.0.join("ready").exists() {
        if let Some(status) = child.try_wait().expect("the child") {
            let mut said = String::new();
            if let Some(mut stderr) = child.stderr.take() {
                let _ = std::io::Read::read_to_string(&mut stderr, &mut said);
            }
            panic!("the child stopped first, {status}: {said}");
        }
        assert!(waiting.elapsed() < CHILD_WAITS, "the child never got to its gesture");
        std::thread::sleep(Duration::from_millis(20));
    }
    child.kill().expect("killed");
    let status = child.wait().expect("gone");
    assert!(!status.success(), "it was killed: {status}");

    let read = |name: &str| fs::read_to_string(dir.0.join(name)).expect("a file");
    for (name, text) in NAMES.iter().zip(originals) {
        assert_eq!(read(name), text, "{name}: no source written");
    }
    // Someone else saves the cue meanwhile, changing another of its numbers.
    let theirs = CUE.replacen("pitch: (0.78, 0.88)", "pitch: (0.7, 0.9)", 1);
    assert_ne!(theirs, CUE);
    fs::write(dir.0.join(NAMES[1]), &theirs).expect("someone else's save");

    let mut editor = editor(&dir.0, None);
    let offers = editor.journal().expect("kept").offers().len();
    assert_eq!(offers, 3, "one for each unsaved document");
    for name in NAMES {
        let path = dir.0.join(name);
        editor.run(Command::Recover(path.clone())).unwrap_or_else(|why| panic!("{name}: {why}"));
        let current = editor.current().expect("taken back");
        assert_eq!(current.path(), path);
        assert_eq!(current.text(), read(&format!("expected/{name}")), "{name}: unchanged");
        assert!(current.is_dirty(), "{name}: unsaved");
        assert_eq!(current.conflict().is_some(), name == NAMES[1], "{name}: a conflict only if it moved on");
    }
    assert!(editor.journal().expect("kept").offers().is_empty());
    for (name, text) in NAMES.iter().zip([WARRIOR, &theirs, SLICE]) {
        assert_eq!(read(name), text, "{name}: still no source written");
    }

    // The cue's edit goes back on top of theirs, and the file waits for a save.
    editor.run(Command::Open(dir.0.join(NAMES[1]))).expect("the cue");
    editor.run(Command::MineOnTop).expect("rebased");
    let rebased = editor.current().expect("the cue").text().to_owned();
    let cue: Cue = sapphire_serialize::from_ron(&rebased).expect("reads");
    assert_eq!((cue.volume_db, cue.pitch), ([-6.0, -1.0], [0.7, 0.9]), "the edit, and theirs");
    assert_eq!(read(NAMES[1]), theirs);
    editor.run(Command::SaveAll).expect("saved");
    assert_eq!(read(NAMES[1]), rebased, "a save writes it, and only a save");
    editor.close_journal();
    assert_eq!(fs::read_dir(dir.0.join("journal")).expect("the journal").count(), 0, "nothing left");
}

fn harness(editor: Editor) -> Harness<'static, Editor> {
    Harness::builder()
        .with_size((1400.0, 900.0))
        .with_accessibility_check(false)
        .build_ui_state(|ui, editor: &mut Editor| editor.ui(ui), editor)
}

/// The entry this session holds of the one document with unsaved text.
fn the_entry(journal: &Journal) -> JournalEntry {
    let mut entries: Vec<_> = fs::read_dir(journal.session())
        .expect("its folder")
        .filter_map(|file| file.ok().map(|file| file.path()))
        .filter(|file| file.to_string_lossy().ends_with(".journal.ron"))
        .collect();
    assert_eq!(entries.len(), 1, "{entries:?}");
    JournalEntry::parse(&fs::read_to_string(entries.remove(0)).expect("an entry")).expect("it reads")
}

/// A drag held for 120 frames of a window writes its document's entry once a frame at most, not once a command
/// (the drag runs two each frame it moves), and what a kill would leave is the text as it stands.
#[test]
fn a_drag_writes_its_entry_once_a_frame_at_most() {
    let dir = TestDir::new("drag");
    let path = dir.0.join("player.moves.ron");
    fs::write(&path, PLAYER).expect("a document");
    let mut editor = editor(&dir.0, Some(path));
    // Kept only to count the commands the frames ran.
    editor.record_to(dir.0.join("count.commands.ron"));
    let mut harness = harness(editor);
    harness.run_steps(3);
    let commands =
        |harness: &Harness<'_, Editor>| harness.state().recorded().expect("recording").commands.len();
    // Whole writes and changes appended (M6 T12f) alike: either is a write of the frame's.
    let writes = |harness: &Harness<'_, Editor>| {
        let stats = harness.state().journal().expect("kept").stats();
        stats.writes + stats.changes
    };
    let (ran, wrote) = (commands(&harness), writes(&harness));

    let start = harness.get_by_label("hit volumes light_1_hit 7..11 start").rect().center();
    let end = harness.get_by_label("hit volumes light_1_hit 7..11 end").rect().center();
    let per_tick = (end.x - start.x + 2.0) / 4.0;
    harness.hover_at(end);
    harness.run_steps(2);
    harness.drag_at(end);
    harness.step();
    let mut frames = 3;
    for frame in 0..120 {
        let ticks = if frame % 2 == 0 { 1.0 } else { 2.0 };
        harness.hover_at(end + egui::vec2(ticks * per_tick, 0.0));
        harness.step();
        frames += 1;
    }
    assert!(harness.state().current().expect("the moves").in_gesture(), "held");
    let (ran, wrote) = ((commands(&harness) - ran) as u64, writes(&harness) - wrote);
    assert!(ran >= 200, "the drag ran a command or two a frame: {ran}");
    assert!(wrote <= frames, "once a frame at most: {wrote} writes over {frames} frames");
    assert!(wrote * 3 <= ran * 2, "fewer writes than commands: {wrote} for {ran}");
    let entry = the_entry(harness.state().journal().expect("kept"));
    assert_eq!(entry.text, harness.state().current().expect("the moves").text(), "the drag as it stands");
    harness.drop_at(end + egui::vec2(2.0 * per_tick, 0.0));
    harness.run_steps(3);
}

/// A value typed in that lands when its field lets go is in the journal at the end of the frame it lands on,
/// not at the next look at the files, a second on.
#[test]
fn a_typed_value_is_journaled_on_the_frame_it_lands() {
    let dir = TestDir::new("typed");
    let path = dir.0.join("player.moves.ron");
    fs::write(&path, PLAYER).expect("a document");
    let mut harness = harness(editor(&dir.0, Some(path)));
    harness.run_steps(3);
    harness.get_by_label("cues swing at 7").click();
    harness.run_steps(3);
    harness.get(By::new().role(Role::TextInput).value("\"swing\"")).focus();
    harness.run_steps(1);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.run_steps(1);
    harness
        .get_all(By::new().role(Role::TextInput))
        .find(|field| field.is_focused())
        .expect("a field has the keyboard")
        .type_text("\"swung\"");
    harness.run_steps(2);
    assert!(!harness.state().current().expect("the moves").text().contains("\"swung\""), "still being typed");
    harness.key_press(Key::Enter);
    let mut frames = 0;
    while !harness.state().current().expect("the moves").text().contains("\"swung\"") {
        assert!(frames < 4, "it lands when the field lets go");
        harness.step();
        frames += 1;
    }
    let entry = the_entry(harness.state().journal().expect("kept"));
    assert!(entry.text.contains("(name: \"swung\", at: 7)"), "kept on the frame it landed");
}

/// An entry is taken back as its own text's kind: a material whose file moved, or went, since the editor that
/// kept it stopped comes back as a material that reads, and its save writes a material's sidecar. One of no kind
/// is refused by its path and stays offered.
#[test]
fn an_entry_comes_back_as_its_own_texts_kind_wherever_its_file_went() {
    let unsaved = WALL.replacen("roughness: 0.9,", "roughness: 0.5,", 1);
    assert_ne!(unsaved, WALL);
    for moved in [true, false] {
        let dir = TestDir::new(if moved { "material_moved" } else { "material_gone" });
        let path = dir.0.join("wall.material.ron");
        fs::write(&path, WALL).expect("a material");
        let mut first = editor(&dir.0, Some(path.clone()));
        first
            .run(Command::SetProperty { path: "roughness".to_owned(), value: "0.5".to_owned() })
            .expect("set");
        assert_eq!(first.current().expect("the material").text(), unsaved);
        // Stopped as a crash stops it: the journal's session is left.
        drop(first);

        let sidecar = dir.0.join("wall.material.ron.meta");
        let now = if moved {
            fs::create_dir_all(dir.0.join("elsewhere")).expect("a folder");
            let now = dir.0.join("elsewhere").join("wall.material.ron");
            fs::rename(&path, &now).expect("moved");
            fs::rename(&sidecar, now.with_extension("ron.meta")).expect("with its sidecar");
            now
        } else {
            fs::remove_file(&path).expect("gone");
            fs::remove_file(&sidecar).expect("its sidecar too");
            path.clone()
        };
        let mut editor = editor(&dir.0, None);
        editor.run(Command::Recover(path.clone())).unwrap_or_else(|why| panic!("moved {moved}: {why}"));
        let current = editor.current().expect("taken back");
        assert_eq!(current.path(), now);
        assert_eq!(current.text(), unsaved);
        // As moves, which it was taken back as before, it wouldn't read.
        assert_eq!(current.document().failure_message(), None, "it reads, as the material it is");
        editor.run(Command::Save).expect("saved");
        assert_eq!(fs::read_to_string(&now).expect("written"), unsaved);
        let meta = fs::read_to_string(now.with_extension("ron.meta")).expect("its sidecar");
        assert!(meta.contains("importer: Material(())"), "a material's sidecar: {meta}");
        editor.close_journal();
    }

    // A fog card's material is no kind this editor edits: an entry of it is refused, and stays offered.
    let dir = TestDir::new("no_kind");
    let path = dir.0.join("mist.material.ron");
    fs::write(&path, MIST).expect("a material of no kind");
    let ended = dir.0.join("journal").join("ended-0");
    fs::create_dir_all(&ended).expect("an ended session");
    fs::write(ended.join("session.lock"), b"").expect("its lock, let go");
    let id: sapphire_assets::AssetId = "a4cfe9cc-8e05-4940-92ad-922472ccb36a".parse().expect("an ID");
    let entry = JournalEntry::new(id, path.clone(), MIST.as_bytes(), MIST.replacen("0.6)", "0.5)", 1), None);
    fs::write(ended.join(format!("{id}.journal.ron")), entry.to_text()).expect("its entry");
    let mut editor = editor(&dir.0, None);
    assert_eq!(editor.journal().expect("kept").offers().len(), 1);
    let why = editor.run(Command::Recover(path.clone())).expect_err("refused");
    assert!(why.contains("mist.material.ron") && why.contains("no kind"), "{why}");
    assert_eq!(editor.journal().expect("kept").offers().len(), 1, "left for a person");
    assert!(editor.current().is_none(), "nothing opened");
    assert!(!dir.0.join("mist.material.ron.meta").exists(), "no sidecar written");
}

/// The entry the frame tests edit: the warrior's first hit volume.
const HIT: &str = "(mv: 0, track: Hitboxes, index: 0)";

/// Runs `commands` (a script's, without its envelope) outside a frame.
fn run(editor: &mut Editor, commands: &str) {
    let script = Script::parse(&format!("(version: 1, commands: [{commands}])")).expect("a script");
    editor.run_script(&script).expect("it ran");
}

/// A frame that changes a document's text twice (Cmd+Z, then Alt+Right, each a command) writes its entry once:
/// at the frame's end, not at each command's, which wrote it twice a frame.
#[test]
fn a_frame_of_two_edits_writes_its_entry_once() {
    let dir = TestDir::new("two_edits");
    let path = dir.0.join("warrior.moves.ron");
    fs::write(&path, WARRIOR).expect("a document");
    let mut editor = editor(&dir.0, Some(path));
    run(&mut editor, &format!("Select(Some({HIT})), Nudge(1), Nudge(1)"));
    // Kept only to count the commands the frames ran.
    editor.record_to(dir.0.join("count.commands.ron"));
    // A pass of the editor's interface is a frame: egui can run a step's more than once.
    let passes = Arc::new(AtomicU64::new(0));
    let counted = Arc::clone(&passes);
    let mut harness =
        Harness::builder().with_size((1400.0, 900.0)).with_accessibility_check(false).build_ui_state(
            move |ui, editor: &mut Editor| {
                counted.fetch_add(1, Ordering::Relaxed);
                editor.ui(ui);
            },
            editor,
        );
    harness.run_steps(3);
    let writes = |harness: &Harness<'_, Editor>| {
        let stats = harness.state().journal().expect("kept").stats();
        stats.writes + stats.changes
    };
    let commands =
        |harness: &Harness<'_, Editor>| harness.state().recorded().expect("recording").commands.len() as u64;
    let before = harness.state().current().expect("the moves").text().to_owned();
    let (wrote, ran, frames) = (writes(&harness), commands(&harness), passes.load(Ordering::Relaxed));
    // Both presses in one frame's input: kittest's own `key_press` gives each event a frame of its own.
    let press = |modifiers, key| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    for _ in 0..40 {
        let events = &mut harness.input_mut().events;
        events.push(press(Modifiers::COMMAND, Key::Z));
        events.push(press(Modifiers::ALT, Key::ArrowRight));
        harness.step();
    }
    let (wrote, ran) = (writes(&harness) - wrote, commands(&harness) - ran);
    let frames = passes.load(Ordering::Relaxed) - frames;
    assert_eq!(
        harness.state().current().expect("the moves").text(),
        before,
        "each frame took back and nudged"
    );
    assert!(ran >= 80, "two edits a step at least: {ran}");
    assert!(wrote >= 20, "each frame's change is written: {wrote} over {frames} frames");
    assert!(wrote <= frames, "once a frame at most: {wrote} writes over {frames} frames");
    assert!(wrote * 2 <= ran, "not once an edit: {wrote} writes for {ran} edits");
    assert_eq!(the_entry(harness.state().journal().expect("kept")).text, before, "what a kill would leave");
}

/// A journal whose folder went fails each write, and is tried again once a second, not each frame, warning once;
/// once the folder's back, the next try writes what's unsaved.
#[test]
fn a_failing_journal_is_tried_once_a_second_until_it_writes() {
    let dir = TestDir::new("failing");
    let path = dir.0.join("warrior.moves.ron");
    fs::write(&path, WARRIOR).expect("a document");
    let mut editor = editor(&dir.0, Some(path));
    run(&mut editor, &format!("Select(Some({HIT})), Nudge(1)"));
    let session = editor.journal().expect("kept").session().to_owned();
    fs::remove_dir_all(&session).expect("the session's folder goes");
    run(&mut editor, "Nudge(1)");
    assert!(editor.journal_failing(), "{:?}", editor.notice());
    let mut harness = harness(editor);
    let failed = |harness: &Harness<'_, Editor>| harness.state().journal().expect("kept").stats().failed;
    let before = failed(&harness);
    // 40 frames of kittest's quarter of a second: ten seconds, so about ten tries, not forty.
    for _ in 0..40 {
        harness.step();
    }
    let tried = failed(&harness) - before;
    assert!((5..=12).contains(&tried), "once a second: {tried} tries over 40 frames of ten seconds");
    assert!(harness.state().journal_failing());
    fs::create_dir_all(&session).expect("the folder's back");
    harness.run_steps(8);
    assert!(!harness.state().journal_failing(), "{:?}", harness.state().notice());
    let text = harness.state().current().expect("the moves").text().to_owned();
    assert_eq!(the_entry(harness.state().journal().expect("kept")).text, text, "written once it could be");
}

/// A recording whose folder went is tried again once a second until it writes, not each frame, and not given
/// up on: the first failed write doesn't count it written.
#[test]
fn a_failing_recording_is_tried_once_a_second_until_it_writes() {
    let dir = TestDir::new("recording");
    let path = dir.0.join("warrior.moves.ron");
    fs::write(&path, WARRIOR).expect("a document");
    let mut editor = editor(&dir.0, Some(path));
    let folder = dir.0.join("recorded");
    fs::create_dir_all(&folder).expect("a folder");
    let file = folder.join("session.commands.ron");
    editor.record_to(file.clone());
    run(&mut editor, &format!("Select(Some({HIT}))"));
    fs::remove_dir_all(&folder).expect("the recording's folder goes");
    run(&mut editor, "Nudge(1)");
    let mut harness = harness(editor);
    let writes = |harness: &Harness<'_, Editor>| harness.state().recording_writes().expect("recording");
    let before = writes(&harness);
    for _ in 0..40 {
        harness.step();
    }
    let tried = writes(&harness) - before;
    assert!((5..=12).contains(&tried), "once a second: {tried} tries over 40 frames of ten seconds");
    fs::create_dir_all(&folder).expect("the folder's back");
    harness.run_steps(8);
    let kept =
        Script::parse(&fs::read_to_string(&file).expect("written once it could be")).expect("it reads");
    assert_eq!(kept.commands.last(), Some(&Command::Nudge(1)), "{kept:?}");
}

/// A graph's layout (M6 T17b), moved and never saved, comes back as a layout, its entry gone once this
/// session's journal holds it.
#[test]
fn a_graph_layout_moved_and_not_saved_comes_back_as_a_layout() {
    let dir = TestDir::new("graph_layout");
    let path = dir.0.join("pair.animgraph.ron");
    fs::write(&path, include_str!("graphs/pair.animgraph.ron")).expect("a graph");
    let mut first = editor(&dir.0, Some(path.clone()));
    run(&mut first, r#"GraphMove([("machines[\"locomotion\"].states[\"air\"]", (300.0, 40.5))])"#);
    let layout = dir.0.join("pair.animgraph.layout.ron");
    let moved = first.current().expect("the layout").text().to_owned();
    assert!(moved.contains("node:"), "{moved}");
    drop(first);

    let mut editor = editor(&dir.0, None);
    assert_eq!(editor.journal().expect("kept").offers().len(), 1, "the layout is offered");
    editor.run(Command::Recover(layout.clone())).expect("taken back");
    let current = editor.current().expect("taken back");
    assert_eq!(current.path(), layout);
    assert_eq!(current.text(), moved);
    assert_eq!(current.document().failure_message(), None, "it reads, as a layout");
    assert!(editor.journal().expect("kept").offers().is_empty(), "its entry went, this session's holding it");
    editor.close_journal();
}

/// A layout taken back while this session's journal can't be written keeps its old entry: a crash now would
/// otherwise lose it from both.
#[test]
fn a_graph_layout_taken_back_while_the_journal_fails_stays_offered() {
    let dir = TestDir::new("graph_layout_failing");
    let path = dir.0.join("pair.animgraph.ron");
    fs::write(&path, include_str!("graphs/pair.animgraph.ron")).expect("a graph");
    let mut first = editor(&dir.0, Some(path.clone()));
    run(&mut first, r#"GraphMove([("machines[\"locomotion\"].states[\"air\"]", (300.0, 40.5))])"#);
    drop(first);

    let layout = dir.0.join("pair.animgraph.layout.ron");
    let mut second = editor(&dir.0, None);
    assert_eq!(second.journal().expect("kept").offers().len(), 1, "the layout is offered");
    let session = second.journal().expect("kept").session().to_owned();
    fs::remove_dir_all(&session).expect("the session's folder goes");
    second.run(Command::Recover(layout)).expect("taken back");
    assert!(second.journal_failing(), "{:?}", second.notice());
    drop(second);

    let third = editor(&dir.0, None);
    assert_eq!(
        third.journal().expect("kept").offers().len(),
        1,
        "still offered: the taking back wasn't journaled"
    );
}

/// Two strokes of an editor that stopped as a crash stops it (M6 G7): the document's text and each tile's bytes,
/// none saved, are offered, and taken back as they were, byte for byte, a tile through its binary entry. A tile a
/// stroke makes is written new as it's made, every kind as the rules place it, which cooks as no tile; the document
/// and every stroke's bytes are written only by a save. Taken back, a tile goes to the document that names it.
#[test]
fn a_stroke_not_saved_comes_back_byte_for_byte() {
    let dir = TestDir::new("foliage_stroke");
    let grove = foliage_cook::Grove::new(&dir.0);
    grove.cook();
    let mut first = foliage_cook::editor(&grove);
    first.keep_journal_at(&dir.0.join("journal"));
    run(
        &mut first,
        r#"FoliageStroke(kind: "fern", from: (-20.0, -6.0), to: (6.0, -6.0), radius: 7.0, density: 0),
        FoliageStroke(kind: "fern", from: (-8.0, -6.0), to: (-8.0, -6.0), radius: 6.0, density: 128)"#,
    );
    let text = first.current().expect("the grove").text().to_owned();
    let tiles: Vec<(sapphire_assets::AssetId, PathBuf, Vec<u8>, Vec<u8>)> = foliage_cook::tiles_of(&text)
        .into_iter()
        .map(|(_, id)| {
            let documents = first.documents();
            let path = documents.path(id).expect("the tile's file").to_owned();
            let on_disk = fs::read(&path).expect("made as it was stroked");
            (id, path, on_disk, documents.binary(id).expect("open").bytes().to_vec())
        })
        .collect();
    assert_eq!(tiles.len(), 4, "the clearing crosses four cells");
    drop(first);

    let mut editor = foliage_cook::editor(&grove);
    editor.keep_journal_at(&dir.0.join("journal"));
    assert_eq!(editor.journal().expect("kept").offers().len(), 5, "the document and its four tiles");
    editor.run(Command::Recover(grove.foliage.clone())).expect("the document");
    assert_eq!(editor.current().expect("taken back").text(), text);
    for (id, path, on_disk, bytes) in &tiles {
        editor.run(Command::Recover(path.clone())).unwrap_or_else(|why| panic!("{}: {why}", path.display()));
        let binary = editor.documents().binary(*id).expect("taken back");
        assert!(binary.bytes() == bytes.as_slice(), "{}: byte for byte", path.display());
        assert!(&fs::read(path).expect("the tile") == on_disk, "nothing written");
    }
    assert!(editor.journal().expect("kept").offers().is_empty(), "each entry went");
    assert_eq!(
        editor.current().expect("a document").path(),
        grove.foliage,
        "the tile's document, which has a pane"
    );
    assert_eq!(
        fs::read_to_string(&grove.foliage).expect("the grove"),
        foliage_cook::GROVE,
        "nothing written"
    );
    editor.run(Command::SaveAll).expect("saved");
    assert_eq!(fs::read_to_string(&grove.foliage).expect("the grove"), text);
    for (_, path, _, bytes) in &tiles {
        assert!(&fs::read(path).expect("the tile") == bytes, "{} saved", path.display());
    }
    editor.close_journal();
}

/// What [`kept_over_bytes`] rewrites its file as.
const NOT_TEXT: [u8; 3] = [0xff, 0xfe, b'\n'];

/// A text kept over a file someone rewrote as bytes that aren't text (`KeepMine`, the only answer to that
/// conflict), edited again and not saved, by an editor stopped as a crash stops it: the file and the text.
fn kept_over_bytes(dir: &TestDir) -> (PathBuf, String) {
    let path = dir.0.join("wall.material.ron");
    fs::write(&path, WALL).expect("a material");
    let mut first = editor(&dir.0, Some(path.clone()));
    let set = |value: &str| Command::SetProperty { path: "roughness".to_owned(), value: value.to_owned() };
    first.run(set("0.5")).expect("set");
    fs::write(&path, NOT_TEXT).expect("rewritten as bytes");
    first.run(Command::Save).expect_err("refused: the file moved on");
    first.run(Command::KeepMine).expect("kept");
    first.run(set("0.4")).expect("set again");
    let text = first.current().expect("the material").text().to_owned();
    assert_eq!(text, WALL.replacen("roughness: 0.9,", "roughness: 0.4,", 1));
    // Stopped as a crash stops it: the journal's session is left.
    drop(first);
    (path, text)
}

/// Such a text comes back from its journal byte for byte and unsaved, though the entry keeps those bytes only as a
/// lossy text whose hash isn't theirs; and a save writes it.
#[test]
fn a_text_kept_over_a_file_that_isnt_text_comes_back_from_its_journal() {
    let dir = TestDir::new("kept_over_bytes");
    let (path, text) = kept_over_bytes(&dir);
    let mut editor = editor(&dir.0, None);
    editor.run(Command::Recover(path.clone())).expect("taken back");
    let current = editor.current().expect("the material");
    assert_eq!(current.text(), text, "byte for byte");
    assert!(current.is_dirty(), "unsaved");
    assert_eq!(fs::read(&path).expect("the file"), NOT_TEXT, "nothing written");
    editor.run(Command::Save).expect("saved");
    assert_eq!(fs::read_to_string(&path).expect("written"), text);
    editor.close_journal();
}

/// What such a text was made over is unknown once its file has moved on: whatever the file holds after the crash,
/// other text or nothing at all, the text comes back in conflict with it, and a save is refused and writes nothing.
#[test]
fn a_text_kept_over_bytes_whose_file_moved_on_comes_back_in_conflict() {
    let other = WALL.replacen("roughness: 0.9,", "roughness: 0.7,", 1);
    for (name, after) in [("other_text", other.as_bytes()), ("emptied", b"" as &[u8])] {
        let dir = TestDir::new(&format!("kept_over_bytes_{name}"));
        let (path, text) = kept_over_bytes(&dir);
        fs::write(&path, after).expect("the file moves on");
        let mut editor = editor(&dir.0, None);
        editor.run(Command::Recover(path.clone())).expect("taken back");
        let current = editor.current().expect("the material");
        assert_eq!(current.text(), text, "{name}: byte for byte");
        assert!(current.conflict().is_some(), "{name}: in conflict");
        editor.poll(1.0e6);
        assert!(editor.current().expect("the material").conflict().is_some(), "{name}: a look keeps it");
        editor.run(Command::Save).expect_err("refused: the file moved on");
        assert_eq!(fs::read(&path).expect("the file"), after, "{name}: nothing written");
        editor.close_journal();
    }
}

fn leave_material(dir: &Path, name: &str, value: &str) -> (PathBuf, String) {
    let path = dir.join(name);
    fs::write(&path, WALL).expect("a material");
    let mut first = editor(dir, Some(path.clone()));
    first.run(Command::SetProperty { path: "roughness".into(), value: value.into() }).expect("set");
    (path, first.current().expect("open").text().to_owned())
}

#[test]
fn a_recovery_button_acts_only_on_its_own_copy() {
    let dir = TestDir::new("choose_offer");
    for value in ["0.3", "0.4", "0.5"] {
        leave_material(&dir.0, "wall.material.ron", value);
    }
    let mut next = editor(&dir.0, None);
    let offered = next.journal().expect("kept").offers().to_vec();
    assert_eq!(offered.len(), 3);
    let path = &offered[0].entry.path;
    for command in [Command::Recover(path.clone()), Command::DropRecovered(path.clone())] {
        let why = next.run(command).expect_err("ambiguous");
        assert!(offered.iter().all(|offer| why.contains(&offer.key)), "{why}");
    }
    let mut ui = harness(next);
    ui.run_steps(3);
    for (label, row) in [("Let them go", 2), ("Take them back", 1)] {
        let mut rows = ui.get_all_by_label(label).collect::<Vec<_>>();
        rows.sort_by(|a, b| a.rect().top().total_cmp(&b.rect().top()));
        rows[row].click();
        drop(rows);
        ui.run_steps(3);
    }
    assert_eq!(ui.state().current().expect("taken").text(), offered[1].entry.text);
    ui.state_mut().run(Command::Recover(path.clone())).expect_err("unsaved edits");
    ui.state_mut().run(Command::DropRecoveredOffer(offered[2].key.clone())).expect_err("stale");
    assert_eq!(ui.state().journal().expect("kept").offers(), &offered[..1]);
    drop(ui);
    let journal = Journal::open(&dir.0.join("journal")).expect("reopen");
    assert_eq!(journal.offers().len(), 2);
    for offer in &offered[..2] {
        assert!(journal.offers().iter().any(|left| left.entry.text == offer.entry.text));
    }
}

#[test]
fn scripts_leave_just_the_unsettled_recoveries_on_either_outcome() {
    use sapphire_editor::cli::{RunArgs, run_script};
    let dir = TestDir::new("script_recovery");
    let (wall, ours) = leave_material(&dir.0, "wall.material.ron", "0.3");
    let (other, also_ours) = leave_material(&dir.0, "other.material.ron", "0.4");
    let theirs = WALL.replacen("roughness: 0.9,", "roughness: 0.7,", 1);
    fs::write(&wall, &theirs).expect("conflict");
    fs::write(dir.0.join("scratch.material.ron"), WALL).expect("scratch");
    let folder = dir.0.join("target");
    fs::create_dir(&folder).expect("nested scripts");
    let root = dir.0.join("journal");
    let run = |file: &str, text: &str| {
        let script = folder.join(file);
        fs::write(&script, text).expect("script");
        run_script(Options::default(), &RunArgs { script, capture: None, journal: Some(root.clone()) })
    };
    let check = |both: bool| {
        let journal = Journal::open(&root).expect("reopen");
        assert_eq!(journal.offers().len(), if both { 2 } else { 1 });
        assert_eq!(journal.offer(&wall).expect("wall").entry.text, ours);
        assert_eq!(fs::read_to_string(&wall).expect("source"), theirs);
        if both {
            assert_eq!(journal.offer(&other).expect("other").entry.text, also_ours);
        }
    };
    run("test.commands.ron", r#"(version:1, commands:[Recover("../other.material.ron"), Undo, Redo])"#)
        .expect("redo the recovery");
    check(true);
    let error = run(
        "test.edit.luau",
        r#"editor.run('Recover("../other.material.ron")')
        editor.step("temporary", function()
            editor.run('SetProperty(path:"roughness", value:"0.9")')
            error("cancel now")
        end)"#,
    )
    .expect_err("cancelled step");
    assert!(error.contains("cancel now"), "{error}");
    check(true);
    run("test.commands.ron", r#"(version:1, commands:[Recover("../wall.material.ron"), Save])"#)
        .expect_err("conflict");
    check(true);
    let error = run(
        "test.commands.ron",
        r#"(version:1, commands:[Recover("../wall.material.ron"), MineOnTop, Save])"#,
    )
    .expect_err("the file changed the recovered field");
    assert!(error.contains("roughness"), "{error}");
    check(true);
    run(
        "test.edit.luau",
        r#"editor.run('Recover("../wall.material.ron")')
        editor.run('Save')"#,
    )
    .expect_err("conflict");
    check(true);
    run(
        "test.edit.luau",
        r#"editor.run('Open("../scratch.material.ron")')
        editor.step("discard", function()
            editor.run('DropRecovered("../wall.material.ron")')
        end)"#,
    )
    .expect_err("a discard cannot be undone");
    check(true);
    run(
        "test.commands.ron",
        r#"(version:1, commands:[Recover("../wall.material.ron"),
        Open("../scratch.material.ron"), SetProperty(path:"roughness", value:"0.2")])"#,
    )
    .expect("read and edit");
    check(true);
    run(
        "test.commands.ron",
        r#"(version:1, commands:[Recover("../wall.material.ron"),
        Recover("../other.material.ron"), SaveAll])"#,
    )
    .expect_err("one conflict");
    check(false);
    assert_eq!(fs::read_to_string(other).expect("saved"), also_ours);
    run("test.edit.luau", r#"editor.run('DropRecovered("../wall.material.ron")')"#)
        .expect("explicit discard");
    assert!(Journal::open(&root).expect("reopen").offers().is_empty());
}

#[test]
fn a_save_ends_recovery_even_if_the_script_keeps_editing() {
    use sapphire_editor::cli::{RunArgs, run_script};
    let dir = TestDir::new("settled");
    let (wall, ours) = leave_material(&dir.0, "wall.material.ron", "0.3");
    let script = dir.0.join("save.commands.ron");
    fs::write(
        &script,
        r#"(version:1, commands:[Recover("wall.material.ron"), Save,
        SetProperty(path:"roughness", value:"0.7")])"#,
    )
    .expect("script");
    let root = dir.0.join("journal");
    run_script(Options::default(), &RunArgs { script, capture: None, journal: Some(root.clone()) })
        .expect("run");
    assert_eq!(fs::read_to_string(wall).expect("saved"), ours);
    assert!(Journal::open(&root).expect("reopen").offers().is_empty());
}

#[test]
fn undoing_take_file_restores_script_recovery_until_redone_or_saved() {
    use sapphire_editor::cli::{RunArgs, run_script};
    for (after, pending, failed) in [
        ("Undo", true, false),
        ("Undo, Open(\"missing.material.ron\")", true, true),
        ("Undo, Redo", false, false),
        (r#"SetProperty(path:"roughness", value:"0.2")"#, false, false),
    ] {
        let dir = TestDir::new("take_undo");
        let (wall, ours) = leave_material(&dir.0, "wall.material.ron", "0.3");
        let theirs = WALL.replacen("roughness: 0.9,", "roughness: 0.7,", 1);
        fs::write(&wall, &theirs).expect("conflict");
        let script = dir.0.join("take.commands.ron");
        fs::write(
            &script,
            format!(r#"(version:1, commands:[Recover("wall.material.ron"), TakeFile, {after}])"#),
        )
        .expect("script");
        let root = dir.0.join("journal");
        let result =
            run_script(Options::default(), &RunArgs { script, capture: None, journal: Some(root.clone()) });
        assert_eq!(result.is_err(), failed, "{after}: {result:?}");
        assert_eq!(fs::read_to_string(&wall).expect("disk"), theirs);
        let journal = Journal::open(&root).expect("reopen");
        assert_eq!(journal.offers().len(), usize::from(pending), "{after}");
        assert_eq!(journal.offer(&wall).map(|offer| &offer.entry.text), pending.then_some(&ours), "{after}");
    }
}

#[test]
fn a_partial_rebase_is_only_available_for_ordinary_edits() {
    for (recover, capped) in [(false, false), (true, false), (true, true)] {
        let dir = TestDir::new("partial_rebase");
        let path = dir.0.join("wall.material.ron");
        fs::write(&path, WALL).expect("material");
        let mut app = editor(&dir.0, Some(path.clone()));
        for (field, value) in [("metallic", "0.2"), ("roughness", "0.3")] {
            app.run(Command::SetProperty { path: field.into(), value: value.into() }).expect("set");
        }
        let ours = app.current().expect("open").text().to_owned();
        let theirs = format!("// on disk\n{}", WALL.replace("roughness: 0.9,", "roughness: 0.7,"));
        fs::write(&path, &theirs).expect("conflict");
        if recover {
            drop(app);
            app = editor(&dir.0, None);
            app.run(Command::Recover(path.clone())).expect("recover");
            if capped {
                let id = app.current().expect("recovered").id();
                app.documents_mut().any_mut(id).expect("open").set_history_limit(1);
            }
            let error = app.run(Command::MineOnTop).expect_err("no partial recovery");
            assert!(error.contains(if capped { "history" } else { "roughness" }), "{error}");
            assert_eq!(app.current().expect("open").text(), ours);
            app.run(Command::KeepMine).expect("the conflict remains");
            app.run(Command::Save).expect("save both edits");
            assert_eq!(fs::read_to_string(path).expect("saved"), ours);
        } else {
            app.poll(100.0);
            app.run(Command::MineOnTop).expect("partial rebase");
            assert_eq!(
                app.current().expect("open").text(),
                theirs.replace("metallic: 0.0,", "metallic: 0.2,")
            );
            assert!(app.notice().expect("reported").trouble);
        }
    }
}
