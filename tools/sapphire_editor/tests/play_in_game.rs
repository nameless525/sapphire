//! Play in game (M6 T19): the game a child process, which Stop, another Play, the editor's drop and the end of its
//! standard input each end, and whose death loses nothing of the editor's; what's saved and cooked while it starts,
//! sent once it listens; and a scripted session whose edits of a graph, a cue table and an effect each reach a
//! running game.
//!
//! All but the last need no GPU: their game is a stand-in, this test binary run again on [`stand_in_game`] alone, which
//! does nothing unless the variable [`STAND_IN`] says how to behave. The last needs the dev sandbox, a cook and a
//! GPU:
//!
//! ```text
//! cargo xtask content
//! cargo build -p sapphire_sandbox --features dev
//! cargo test -p sapphire_editor --test play_in_game -- --ignored
//! ```
//!
//! `SAPPHIRE_SANDBOX` names another sandbox binary.

use std::io::Read as _;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use std::{env, fs};

use sapphire_assets::pack::{Codec, PackAsset, write_pack};
use sapphire_assets::{AssetId, AssetKind, MemoryPackSource};
use sapphire_editor::commands::{Command, Script};
use sapphire_editor::cook::{CookRefusal, Cooked, Runner, Running};
use sapphire_editor::game::{Game, GameTarget, Launcher, Sandbox};
use sapphire_editor::link::Pushed;
use sapphire_editor::{Editor, Options};
use sapphire_livelink::protocol::{DeviceStatus, PackOutcome, ReplyBody, TerrainApplied, TerrainEdit};
use sapphire_livelink::{Client, LinkMode, LiveLink, LivePacks, Push};
use sapphire_time::Stopwatch;

const SLICE: &str = include_str!("../../../crates/sapphire_moves/test_content/slice.moves.ron");
const GRAPH: &str = include_str!("../../../content/lookdev/character/character.animgraph.ron");
const CUES: &str = include_str!("../../../crates/sapphire_cues/default_cues.ron");
const EFFECTS: &str = include_str!("../../../crates/sapphire_vfx/default_effects.ron");

/// Says the stand-in is wanted, and how it behaves: `runs <folder>`, beating in `<folder>/beat` until it's killed
/// or its standard input ends. The other modes simulate an early exit, timeout or failure.
const STAND_IN: &str = "SAPPHIRE_EDITOR_STAND_IN_GAME";
/// How long anything here has to happen, under a loaded machine.
const PATIENCE: Duration = Duration::from_secs(60);

struct TestDir(PathBuf);

impl TestDir {
    fn new(name: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir =
            env::temp_dir().join(format!("sapphire_editor_game_{name}_{}_{unique}", std::process::id()));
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

/// The stand-in: does nothing as a test of its own.
#[test]
fn stand_in_game() {
    let Ok(how) = env::var(STAND_IN) else { return };
    match how.split_once(' ') {
        Some(("record", folder)) => {
            let folder = Path::new(folder);
            let mut buffer = [0u8; 1];
            assert_eq!(std::io::stdin().read(&mut buffer).unwrap(), 0);
            fs::write(folder.join("beat"), "saving").unwrap();
            let started = Stopwatch::start();
            while !folder.join("release").exists() {
                assert!(started.elapsed() < Duration::from_secs(5), "UI stalled waiting for Stop");
                std::thread::sleep(Duration::from_millis(5));
            }
            fs::write(env::var_os("SAPPHIRE_TEST_RECORDING").unwrap(), b"finished").unwrap();
        }

        None if how == "early" => {}
        None if how == "hang" => std::thread::sleep(PATIENCE),
        None if how == "failed-eof" => {
            std::io::copy(&mut std::io::stdin(), &mut std::io::sink()).expect("read to EOF");
            eprintln!("standard input ended");
            std::process::exit(10);
        }
        Some(("runs", folder)) => {
            let beat = Path::new(folder).join("beat");
            // As the sandbox's `--quit-on-stdin-eof` does.
            std::thread::spawn(|| {
                let mut buffer = [0_u8; 64];
                while matches!(std::io::stdin().read(&mut buffer), Ok(read) if read > 0) {}
                std::process::exit(0);
            });
            let mut count = 0_u64;
            loop {
                fs::write(&beat, count.to_string()).expect("a beat");
                std::thread::sleep(Duration::from_millis(20));
                count += 1;
            }
        }
        _ => {
            eprintln!("stand-in: loading the zone");
            eprintln!("stand-in: about to fail on purpose");
            std::process::exit(3);
        }
    }
}

/// Starts [`stand_in_game`] as the game, behaving as `how` says.
#[derive(Debug)]
struct StandIn(String);

impl Launcher for StandIn {
    fn command(&self, _: &GameTarget, _: &Path, folder: &Path) -> Result<Process, String> {
        let mut command = Process::new(env::current_exe().map_err(|error| error.to_string())?);
        command.env("SAPPHIRE_TEST_RECORDING", folder.join("play.sreplay"));
        command.args(["stand_in_game", "--exact", "--nocapture", "--test-threads=1"]).env(STAND_IN, &self.0);
        Ok(command)
    }
}

/// An editor on a copy of the slice's moves, with an edit of it unsaved, its journal kept, and its link pointed at
/// a port nothing listens on.
fn editor_with_an_edit(dir: &Path) -> Editor {
    let path = dir.join("slice.moves.ron");
    fs::write(&path, SLICE).expect("a document");
    let mut editor = Editor::new(Options {
        file: Some(path),
        content: Some(dir.join("no cook here")),
        link: Some("127.0.0.1:9".parse().expect("an address")),
        pipeline: None,
        game: None,
    });
    editor.keep_journal_at(&dir.join("journal"));
    editor
        .run(Command::SetWindow {
            entry: sapphire_editor::edits::EntryRef {
                mv: 0,
                track: sapphire_editor::edits::Track::Hitboxes,
                index: 0,
            },
            from: 4,
            to: 9,
        })
        .expect("an edit");
    editor
}

fn zone() -> GameTarget {
    GameTarget::Zone("lantern_ward".to_owned())
}

/// Waits for `folder`'s beat file, and says what it holds.
fn first_beat(folder: &Path) -> String {
    let beat = folder.join("beat");
    let waited = Stopwatch::start();
    loop {
        if let Ok(text) = fs::read_to_string(&beat)
            && !text.is_empty()
        {
            return text;
        }
        assert!(waited.elapsed() < PATIENCE, "the game never beat");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Whether `folder`'s beat has stopped: the stand-in that beat there is gone.
fn beat_stopped(folder: &Path) -> bool {
    let beat = folder.join("beat");
    let last = fs::read_to_string(&beat).unwrap_or_default();
    std::thread::sleep(Duration::from_millis(300));
    fs::read_to_string(&beat).unwrap_or_default() == last
}

/// Every file of the journal but a session's lock, in its folders too, with its bytes.
fn journal_of(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut files = Vec::new();
    let mut folders = vec![dir.join("journal")];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).expect("a journal") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            // A running session's lock is empty, and Windows refuses to read a file another handle has locked.
            if path.file_name().is_some_and(|name| name == "session.lock") {
                continue;
            }
            let bytes = fs::read(&path).expect("its bytes");
            files.push((path, bytes));
        }
    }
    files.sort();
    files
}

/// A launcher that can't start anything.
#[derive(Debug)]
struct NoGame;

impl Launcher for NoGame {
    fn command(&self, _: &GameTarget, _: &Path, _: &Path) -> Result<Process, String> {
        Err("no game here".to_owned())
    }
}

/// A cook that lands at once, having written `files`.
#[derive(Debug)]
struct Wrote(Vec<PathBuf>);

impl Runner for Wrote {
    fn reads(&self, _: &Path) -> bool {
        true
    }

    fn start(&mut self, _: bool) -> Result<Option<Box<dyn Running>>, CookRefusal> {
        Ok(Some(Box::new(Wrote(self.0.clone()))))
    }
}

impl Running for Wrote {
    fn finish(&mut self, _: bool) -> Option<Result<Cooked, CookRefusal>> {
        Some(Ok(Cooked { packs: vec!["shared".to_owned()], files: self.0.clone() }))
    }
}

/// A stand-in cook which publishes a generation on completion. A window has to poll twice.
#[derive(Clone, Debug)]
struct Publish {
    landed: Arc<AtomicU32>,
    ready: bool,
    refuse: bool,
}

impl Runner for Publish {
    fn reads(&self, _: &Path) -> bool {
        true
    }

    fn start(&mut self, _: bool) -> Result<Option<Box<dyn Running>>, CookRefusal> {
        Ok(Some(Box::new(self.clone())))
    }
}

impl Running for Publish {
    fn finish(&mut self, wait: bool) -> Option<Result<Cooked, CookRefusal>> {
        if !wait && !std::mem::replace(&mut self.ready, true) {
            return None;
        }
        if self.refuse {
            return Some(Err(CookRefusal::general("missing mesh")));
        }
        self.landed.fetch_add(1, Ordering::Relaxed);
        Some(Ok(Cooked::default()))
    }
}

impl Launcher for Publish {
    fn command(&self, _: &GameTarget, _: &Path, _: &Path) -> Result<Process, String> {
        assert!(!self.refuse, "started despite a cook failure");
        Err(format!("saw generation {}", self.landed.load(Ordering::Relaxed)))
    }
}

#[test]
fn quitting_with_a_save_drains_the_cook_before_the_editor_goes() {
    for save_first in [false, true] {
        let dir = TestDir::new("quit");
        let mut editor = editor_with_an_edit(&dir.0);
        let publish = Publish { landed: Arc::default(), ready: false, refuse: false };
        editor.cook_with(Box::new(publish.clone()));
        if save_first {
            editor.run(Command::Save).expect("save");
        }
        editor.run(Command::Quit).expect("quit");
        if !save_first {
            editor.run(Command::SaveAndQuit).expect("save and quit");
        }
        assert!(editor.may_quit());
        drop(editor);
        assert_eq!(publish.landed.load(Ordering::Relaxed), 1);
    }
}

#[test]
fn scripted_play_waits_for_the_saves_cook_and_propagates_its_failure() {
    for refuse in [false, true] {
        let dir = TestDir::new("publish");
        let mut editor = editor_with_an_edit(&dir.0);
        let publish = Publish { landed: Arc::default(), ready: false, refuse };
        editor.cook_with(Box::new(publish.clone()));
        editor.play_with(Box::new(publish));
        let script = Script::new(vec![Command::Save, Command::PlayInGame(zone()), Command::Close]);
        let error = editor.run_script(&script).expect_err("the launcher or the cook refuses");
        assert_eq!(error.index, 2);
        let expected = if refuse { "missing mesh" } else { "saw generation 1" };
        assert!(error.why.contains(expected), "{}", error.why);
        assert!(editor.current().is_some());
    }
}

#[test]
fn play_in_a_window_waits_for_the_last_cook_and_can_be_cancelled() {
    for cancel in [false, true] {
        let dir = TestDir::new("queued");
        let mut editor = editor_with_an_edit(&dir.0);
        let publish = Publish { landed: Arc::default(), ready: false, refuse: false };
        editor.cook_with(Box::new(publish));
        editor.play_with(Box::new(StandIn(format!("runs {}", dir.0.display()))));
        let address = editor.link().address();
        editor.run(Command::Save).expect("first save");
        editor.poll(1.0);
        editor.run(Command::Undo).expect("undo");
        editor.run(Command::Save).expect("second save");
        editor.run(Command::PlayInGame(zone())).expect("queued");
        assert!(editor.game().is_none());
        if cancel {
            editor.run(Command::StopGame).expect("cancelled");
            assert_eq!(editor.link().address(), address);
        }
        for time in 2..=5 {
            editor.poll(f64::from(time));
            if editor.cooks_landed() < 2 {
                assert!(editor.game().is_none());
            }
        }
        assert_eq!(editor.cooks_landed(), 2);
        assert_eq!(editor.game().is_some(), !cancel);
    }
}

/// A game's live link with nothing behind it: it takes every document, pack and terrain edit, and keeps their names,
/// each document's text and each terrain edit.
struct FakeGame {
    address: SocketAddr,
    seen: Arc<Mutex<Vec<String>>>,
    texts: Arc<Mutex<Vec<String>>>,
    terrain: Arc<Mutex<Vec<TerrainEdit>>>,
    refuse_documents: Arc<AtomicBool>,
    pack_answer: Arc<Mutex<PackOutcome>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl FakeGame {
    fn start() -> Self {
        Self::refusing_terrain(None)
    }

    /// A game that refuses its `refused`th terrain request, counted from 1, taking nothing of it (M6 W14c): a push
    /// the link split in parts, refused at its second, leaves its first laid and the rest lost, mid-tile.
    fn refusing_terrain(refused: Option<usize>) -> Self {
        let packs = Arc::new(LivePacks::new(MemoryPackSource::new()));
        let link =
            LiveLink::start(LinkMode::Listen(SocketAddr::from(([127, 0, 0, 1], 0))), packs).expect("a link");
        let address = link.address();
        let (seen, stop) = (Arc::new(Mutex::new(Vec::new())), Arc::new(AtomicBool::new(false)));
        let (texts, terrain) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(Vec::new())));
        let refuse_documents = Arc::new(AtomicBool::new(false));
        let pack_answer = Arc::new(Mutex::new(PackOutcome::default()));
        let thread = std::thread::spawn({
            let refuse_documents = Arc::clone(&refuse_documents);
            let pack_answer = Arc::clone(&pack_answer);
            let (seen, texts, stop) = (Arc::clone(&seen), Arc::clone(&texts), Arc::clone(&stop));
            let terrain = Arc::clone(&terrain);
            move || {
                let mut requests = 0;
                while !stop.load(Ordering::Relaxed) {
                    match link.poll() {
                        Some(Push::Status { reply }) => {
                            reply.reply(ReplyBody::Status(DeviceStatus::default()))
                        }
                        Some(Push::Document { origin, text, reply, .. }) => {
                            seen.lock().expect("seen").push(origin);
                            texts.lock().expect("texts").push(text);
                            if refuse_documents.load(Ordering::Relaxed) {
                                reply.refuse("bad moves");
                            } else {
                                reply.reply(ReplyBody::DocumentApplied { owner: "moves".to_owned() });
                            }
                        }
                        Some(Push::Pack { pack, reply }) => {
                            seen.lock().expect("seen").push(pack.name().to_owned());
                            let answer = pack_answer.lock().expect("pack answer").clone();
                            reply.reply(ReplyBody::PackApplied(answer));
                        }
                        Some(Push::Terrain { reply, .. }) if Some(requests + 1) == refused => {
                            requests += 1;
                            reply.refuse("refused on purpose");
                        }
                        Some(Push::Terrain { edit, reply }) => {
                            requests += 1;
                            let tiles = edit.tiles.len() as u32;
                            terrain.lock().expect("terrain").push(edit);
                            reply.reply(ReplyBody::TerrainApplied(TerrainApplied { tiles, colliders: 0 }));
                        }
                        Some(_) => {}
                        None => std::thread::sleep(Duration::from_millis(2)),
                    }
                }
            }
        });
        Self { address, seen, texts, terrain, refuse_documents, pack_answer, stop, thread: Some(thread) }
    }

    /// Each terrain edit it took, in order.
    fn terrain(&self) -> Vec<TerrainEdit> {
        self.terrain.lock().expect("terrain").clone()
    }

    fn seen(&self) -> Vec<String> {
        self.seen.lock().expect("seen").clone()
    }

    /// The text of each document it took, in order.
    fn texts(&self) -> Vec<String> {
        self.texts.lock().expect("texts").clone()
    }
}

impl Drop for FakeGame {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Polls `editor` until `done`.
fn poll_until(editor: &mut Editor, what: &str, mut done: impl FnMut(&Editor) -> bool) {
    let waited = Stopwatch::start();
    while !done(editor) {
        assert!(waited.elapsed() < PATIENCE, "never saw {what}");
        editor.poll(waited.elapsed().as_secs_f64());
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Runs `commands`, a version-1 script's list, as `--run` does: each waits for the game playing to answer.
fn script(editor: &mut Editor, dir: &Path, commands: &str) {
    let path = dir.join("steps.commands.ron");
    fs::write(&path, format!("(version: 1, commands: [{commands}])")).expect("a script");
    let script = Script::read(&path).unwrap_or_else(|error| panic!("{error}"));
    editor.run_script(&script).unwrap_or_else(|error| panic!("{error}"));
}

/// The tiles the editor holds, by their files' names (`hills.<x>.<z>.tile`), as their cells and bytes.
fn tiles_held(editor: &Editor) -> std::collections::BTreeMap<[i32; 2], Vec<u8>> {
    let documents = editor.documents();
    (documents.ids())
        .filter_map(|id| {
            let path = documents.path(id)?;
            let name = path.file_name()?.to_str()?;
            let parts: Vec<&str> = name.strip_suffix(".tile")?.split('.').collect();
            let cell = [parts[1].parse().ok()?, parts[2].parse().ok()?];
            Some((cell, documents.binary(id)?.bytes().to_vec()))
        })
        .collect()
}

/// The `hills` zone's ID, in [`hills`].
const HILLS_ZONE: &str = "7e44a1b0-0000-4000-8000-0000000000a1";

/// An editor on a zone `hills` of two by two cells of `cell_size` metres in `dir`, naming a terrain of flat tiles
/// at 2 m on one layer, written and saved by the editor: its link pointed at a port nothing listens on.
fn hills(dir: &Path, cell_size: f32) -> Editor {
    const ZONE: &str = HILLS_ZONE;
    const TERRAIN: &str = "7e44a1b0-0000-4000-8000-0000000000a2";
    let content = dir.join("content/h");
    fs::create_dir_all(&content).expect("its folder");
    let write = |name: &str, id: Option<&str>, text: String| {
        let path = content.join(name);
        fs::write(&path, text).expect("a document");
        if let Some(id) = id {
            let sidecar = sapphire_document::identity::sidecar_text(AssetId::from_text(id), None);
            fs::write(sapphire_document::identity::sidecar_path(&path), sidecar).expect("its sidecar");
        }
    };
    write(
        "hills.zone.ron",
        Some(ZONE),
        format!(
            r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: {cell_size:?}), terrain: Some("{TERRAIN}")))"#
        ),
    );
    let layer = r#"(name: "grass", albedo: "7e44a1b0-0000-4000-8000-0000000000b1", normal: "7e44a1b0-0000-4000-8000-0000000000b2", tiling: 4.0)"#;
    write(
        "hills.terrainlayers.ron",
        Some("7e44a1b0-0000-4000-8000-0000000000a3"),
        format!(r#"(type: "sapphire::zone::TerrainLayersDocument", version: 1, data: (layers: [{layer}]))"#),
    );
    write(
        "hills.terrain.ron",
        Some(TERRAIN),
        r#"(type: "sapphire::zone::TerrainDocument", version: 1, data: (spacing: 1.0, heights: (min: 0.0, max: 65.535), layers: "7e44a1b0-0000-4000-8000-0000000000a3", cells: (min: (0, 0), max: (1, 1)), tiles: []))"#.to_owned(),
    );
    let mut editor = Editor::new(Options {
        file: None,
        content: Some(dir.join("no cook here")),
        link: Some("127.0.0.1:9".parse().expect("an address")),
        pipeline: None,
        game: None,
    });
    editor.documents_mut().set_roots(vec![dir.join("content")]);
    editor.documents_mut().rescan().expect("a look");
    script(
        &mut editor,
        dir,
        r#"Open("content/h/hills.zone.ron"), Open("content/h/hills.terrain.ron"), TerrainTiles(height: 2.0, layer: 0), SaveAll"#,
    );
    editor
}

/// Plays `hills` in a stand-in game beating in `dir`, which says `device` is where it listens.
fn play_hills(editor: &mut Editor, dir: &Path, device: &FakeGame) {
    play_zone(editor, dir, device, "hills");
}

fn play_zone(editor: &mut Editor, dir: &Path, device: &FakeGame, name: &str) {
    editor.play_with(Box::new(StandIn(format!("runs {}", dir.display()))));
    editor.run(Command::PlayInGame(GameTarget::Zone(name.to_owned()))).expect("it plays");
    first_beat(dir);
    let folder = editor.game().expect("playing").log_path().parent().expect("its folder").to_owned();
    fs::write(folder.join("link.address"), device.address.to_string()).expect("the address");
}

/// `edits` laid in order on `laid`, a tile at a time, as the game lays them.
fn lay(laid: &mut std::collections::BTreeMap<[i32; 2], Vec<u8>>, edits: &[TerrainEdit]) {
    for edit in edits {
        for tile in &edit.tiles {
            let bytes = laid.get_mut(&tile.cell).expect("a cell of the terrain");
            for write in &tile.writes {
                let at = write.at as usize;
                bytes[at..at + write.bytes.len()].copy_from_slice(&write.bytes);
            }
        }
    }
}

#[test]
fn shared_terrain_edits_and_undo_follow_the_playing_zone() {
    let dir = TestDir::new("two_zones");
    let mut editor = hills(&dir.0, 4.0);
    let other = AssetId::from_bytes([6; 16]);
    let path = dir.0.join("content/h/other.zone.ron");
    fs::copy(dir.0.join("content/h/hills.zone.ron"), &path).expect("another zone");
    let sidecar = sapphire_document::identity::sidecar_text(other, None);
    fs::write(sapphire_document::identity::sidecar_path(&path), sidecar).expect("another sidecar");
    editor.documents_mut().rescan().expect("both zones");
    editor.run(Command::Open(path)).expect("open other");
    editor.run(Command::Open(dir.0.join("content/h/hills.terrain.ron"))).expect("terrain");
    let before = tiles_held(&editor);
    for (name, zone) in [("hills", AssetId::from_text(HILLS_ZONE)), ("other", other)] {
        let device = FakeGame::start();
        play_zone(&mut editor, &dir.0, &device, name);
        // Wait for the address before the first stroke.
        poll_until(&mut editor, "the game", |editor| editor.link().device().is_some());
        script(
            &mut editor,
            &dir.0,
            "TerrainEdit(edit: Raise(1.0), centre: (4.0, 4.0), radius: 2.0, strength: 1.0, falloff: 0.5), Undo",
        );
        let pushes = device.terrain();
        assert_eq!(pushes.len(), 2, "{name}");
        assert!(pushes.iter().all(|push| push.zone == zone));
        let mut laid = before.clone();
        lay(&mut laid, &pushes[..1]);
        assert!(laid != before);
        lay(&mut laid, &pushes[1..]);
        assert!(laid == before);
        editor.run(Command::StopGame).expect("stop");
    }
}

/// A brush's strokes while a game plays their zone (M6 W14b) go to it at the end of each frame that dabbed, by the
/// terrain's file name, each frame's runs a tile at a time, a stroke's first dab on a tile sending it whole: laid in
/// order on the tiles the game had, they make the tiles the stroke wrote, the seams at the four cells' corner
/// included, and the game's answer is the push's. A cancel, an undo and a redo each send the tiles they moved whole,
/// so the game's tiles are the editor's after each.
#[test]
fn a_stroke_reaches_a_game_playing_its_zone_a_frame_at_a_time() {
    const ZONE: &str = HILLS_ZONE;
    let dir = TestDir::new("terrain");
    let mut editor = hills(&dir.0, 4.0);
    let before = tiles_held(&editor);
    assert_eq!(before.len(), 4);

    let device = FakeGame::start();
    play_hills(&mut editor, &dir.0, &device);
    let down = |x: f32| format!("from: ({x:?}, 50.0, 4.0), toward: (0.0, -1.0, 0.0), pressure: 1.0");
    script(
        &mut editor,
        &dir.0,
        &format!(
            r#"Open("content/h/hills.zone.ron"), Brush(Some((paints: Terrain(Raise(1.0)), radius: 2.0, strength: 0.8, falloff: 0.5))), BrushDown({}), BrushTo({}), BrushTo({}), BrushTo({})"#,
            down(1.0),
            down(1.2),
            down(3.0),
            down(4.0)
        ),
    );
    let after = tiles_held(&editor);
    assert_ne!(after, before, "the stroke raised them");
    let pushed = device.terrain();
    assert_eq!(pushed.len(), 3, "a push a frame that dabbed, and none for the one that didn't");
    assert!(pushed.iter().all(|edit| edit.zone == AssetId::from_text(ZONE) && edit.side == 5), "{pushed:?}");
    assert_eq!(pushed[2].tiles.len(), 4, "the corner's dab wrote all four tiles");
    assert!(
        matches!(editor.link().answer("hills.terrain.ron"), Some(Pushed::Took { owner, .. }) if owner.contains("4 tiles"))
    );
    // A stroke's first dab on each tile sends it whole, one run of its body from the header's end.
    let whole = |tile: &sapphire_livelink::protocol::TileWrites| {
        tile.writes.len() == 1
            && tile.writes[0].at == 64
            && tile.writes[0].bytes.len() == before[&tile.cell].len() - 64
    };
    let mut sent = std::collections::BTreeSet::new();
    for tile in pushed.iter().flat_map(|edit| &edit.tiles) {
        let first = sent.insert(tile.cell);
        assert_eq!(whole(tile), first, "cell {:?}: whole at the stroke's first dab on it alone", tile.cell);
    }
    // Laid in order on what the game had, the runs make what the stroke wrote.
    let mut laid = before.clone();
    lay(&mut laid, &pushed);
    assert!(laid == after, "the game's tiles are the editor's");

    // Escape mid-stroke takes it back with nothing pushed by the stroke itself: the tiles the game took go to it
    // whole, as the editor holds them again.
    script(&mut editor, &dir.0, "BrushCancel");
    assert!(tiles_held(&editor) == before, "the cancel took the stroke back");
    let mut taken = pushed.len();
    let pushed = device.terrain();
    assert!(pushed.len() > taken && pushed[taken..].iter().all(|edit| edit.tiles.iter().all(whole)));
    lay(&mut laid, &pushed[taken..]);
    assert!(laid == before, "the game's tiles are the editor's after a cancel");

    // A command's stroke, then its undo: the game's tiles are the editor's after each.
    taken = pushed.len();
    script(
        &mut editor,
        &dir.0,
        r#"Open("content/h/hills.terrain.ron"), TerrainEdit(edit: Raise(1.0), centre: (4.0, 4.0), radius: 2.0, strength: 1.0, falloff: 0.5)"#,
    );
    let raised = tiles_held(&editor);
    assert!(raised != before, "the command raised them");
    let pushed = device.terrain();
    lay(&mut laid, &pushed[taken..]);
    assert!(laid == raised, "the game's tiles are the editor's after the command");
    taken = pushed.len();
    script(&mut editor, &dir.0, "Undo");
    assert!(tiles_held(&editor) == before, "the undo took the command back");
    let pushed = device.terrain();
    assert!(pushed.len() > taken, "the undo sent the tiles it moved");
    lay(&mut laid, &pushed[taken..]);
    assert!(laid == before, "the game's tiles are the editor's after an undo");
    taken = pushed.len();
    script(&mut editor, &dir.0, "Redo");
    assert!(tiles_held(&editor) == raised, "the redo put the command back");
    let pushed = device.terrain();
    assert!(pushed.len() > taken, "the redo sent the tiles it moved");
    lay(&mut laid, &pushed[taken..]);
    assert!(laid == raised, "the game's tiles are the editor's after a redo");
    editor.run(Command::StopGame).expect("stops");
}

/// A push the game refuses mid-stroke (M6 W14c) is made good with no further stroke: its tiles go whole again from
/// the document as it is then, so laid in order on the tiles the game had, what it took makes the editor's tiles
/// after the frame that was refused, and after the stroke's end. The script's wait reads the heal's answer.
#[test]
fn a_push_refused_mid_stroke_heals_with_no_further_stroke() {
    let dir = TestDir::new("terrain_refused");
    let mut editor = hills(&dir.0, 4.0);
    let before = tiles_held(&editor);
    // The stroke's second frame, its first `BrushTo`, is refused whole.
    let device = FakeGame::refusing_terrain(Some(2));
    play_hills(&mut editor, &dir.0, &device);
    let at = |x: f32| format!("from: ({x:?}, 50.0, 4.0), toward: (0.0, -1.0, 0.0), pressure: 1.0");
    script(
        &mut editor,
        &dir.0,
        &format!(
            r#"Open("content/h/hills.zone.ron"), Brush(Some((paints: Terrain(Raise(1.0)), radius: 2.0, strength: 0.8, falloff: 0.5))), BrushDown({}), BrushTo({})"#,
            at(3.6),
            at(4.0)
        ),
    );
    let mut laid = before.clone();
    lay(&mut laid, &device.terrain());
    assert!(
        laid == tiles_held(&editor),
        "the refused frame's tiles went whole again: the game's are the editor's"
    );
    assert!(
        matches!(editor.link().answer("hills.terrain.ron"), Some(Pushed::Took { .. })),
        "the heal's answer is the file's: {:?}",
        editor.link().answer("hills.terrain.ron")
    );
    script(&mut editor, &dir.0, &format!("BrushTo({}), BrushUp", at(4.4)));
    let mut laid = before.clone();
    lay(&mut laid, &device.terrain());
    assert!(
        laid != before && laid == tiles_held(&editor),
        "the game's tiles are the editor's at the stroke's end"
    );
    editor.run(Command::StopGame).expect("stops");
}

/// A push the link splits in parts, whose second part the game refuses (M6 W14c), leaves a tile part-written, its
/// first run laid and the rest lost: the editor sends every tile of that push whole again with no further stroke,
/// and the game's tiles end the editor's. Cells of 418 m make tiles of 419 samples a side, about 2.1 MB each, which
/// go whole in runs of at most 1 MiB, and a part of at most 2 MiB carries one such run: a first dab on four of them
/// sends twelve parts, the first a tile's first run alone.
#[test]
fn a_part_lost_mid_tile_heals_with_no_further_stroke() {
    let dir = TestDir::new("terrain_part_lost");
    let mut editor = hills(&dir.0, 418.0);
    let before = tiles_held(&editor);
    let device = FakeGame::refusing_terrain(Some(2));
    play_hills(&mut editor, &dir.0, &device);
    let at = |x: f32| format!("from: ({x:?}, 50.0, 418.0), toward: (0.0, -1.0, 0.0), pressure: 1.0");
    script(
        &mut editor,
        &dir.0,
        &format!(
            r#"Open("content/h/hills.zone.ron"), Brush(Some((paints: Terrain(Raise(1.0)), radius: 2.0, strength: 0.8, falloff: 0.5))), BrushDown({})"#,
            at(418.0)
        ),
    );
    let edited = tiles_held(&editor);
    let taken = device.terrain();
    // The first part landed alone, a tile's first run and not the rest of it: the game's tiles aren't the editor's.
    let [first_part] = taken[0].tiles.as_slice() else {
        panic!("the first part is one tile's: {:?}", taken[0])
    };
    let body = before[&first_part.cell].len() - 64;
    let carried: usize = first_part.writes.iter().map(|write| write.bytes.len()).sum();
    assert!(carried > 0 && carried < body, "the push was cut mid-tile: {carried} of {body} bytes");
    let mut first = before.clone();
    lay(&mut first, &taken[..1]);
    assert!(first != edited, "the refused parts held the stroke's change");
    let mut laid = before.clone();
    lay(&mut laid, &taken);
    assert!(laid == edited, "the push's tiles went whole again: the game's are the editor's");
    assert!(taken.len() > 2, "the heal went in parts too: {} pushes", taken.len());
    script(&mut editor, &dir.0, &format!("BrushTo({}), BrushUp", at(419.0)));
    let mut laid = before.clone();
    lay(&mut laid, &device.terrain());
    assert!(laid == tiles_held(&editor), "the game's tiles are the editor's at the stroke's end");
    editor.run(Command::StopGame).expect("stops");
}

/// A frame's brush runs, still waiting for the frame's end, go nowhere when that frame stops the game (M6 W14c), nor
/// when it plays another in its place that fails to start, giving the link back to the device it had before: the game
/// took the stroke's earlier frames, and nothing after them, and nothing waits on the link.
#[test]
fn a_frames_terrain_runs_go_nowhere_after_stop_or_a_play_that_replaces_the_game() {
    #[derive(Debug)]
    struct Refuses;
    impl Launcher for Refuses {
        fn command(&self, _: &GameTarget, _: &Path, _: &Path) -> Result<Process, String> {
            Err("no game here".to_owned())
        }
    }
    let ctx = egui::Context::default();
    let frame = |editor: &mut Editor, commands: Vec<Command>| {
        for command in commands {
            editor.ask(command);
        }
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| editor.ui(ui));
        output.textures_delta.clear();
    };
    let before_game: SocketAddr = "127.0.0.1:9".parse().expect("an address");
    for (name, stop) in [("stop", true), ("replaced", false)] {
        let dir = TestDir::new(&format!("terrain_drop_{name}"));
        let mut editor = hills(&dir.0, 4.0);
        let device = FakeGame::start();
        play_hills(&mut editor, &dir.0, &device);
        script(
            &mut editor,
            &dir.0,
            r#"Open("content/h/hills.zone.ron"), Brush(Some((paints: Terrain(Raise(1.0)), radius: 2.0, strength: 0.8, falloff: 0.5))), BrushDown(from: (3.6, 50.0, 4.0), toward: (0.0, -1.0, 0.0), pressure: 1.0)"#,
        );
        let taken = device.terrain().len();
        assert!(taken > 0, "{name}: the game took the stroke's first frame");
        let ending = if stop {
            Command::StopGame
        } else {
            editor.play_with(Box::new(Refuses));
            Command::PlayInGame(GameTarget::Zone("hills".to_owned()))
        };
        frame(
            &mut editor,
            vec![
                Command::BrushTo { from: [4.0, 50.0, 4.0], toward: [0.0, -1.0, 0.0], pressure: 1.0 },
                ending,
            ],
        );
        assert!(editor.game().is_none(), "{name}: no game plays");
        assert_eq!(editor.link().address(), Some(before_game), "{name}: the link's back");
        assert!(!editor.link().is_waiting(), "{name}: the frame's runs went nowhere");
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(device.terrain().len(), taken, "{name}: the game took nothing after the frame");
    }
}

/// A whole tile of the largest side (M6 W14b), 12.6 MB: its runs, split as the link splits a merged push, go in parts
/// a frame carries, each cut a multiple of 4 bytes from the header's end, and laid in order on another tile of that
/// side, as the game lays them, they make it.
#[test]
fn a_whole_tile_of_the_largest_side_goes_in_frames_and_lands_whole() {
    use sapphire_livelink::protocol::{MAX_FRAME, TileWrite, TileWrites};
    use sapphire_zone::terrain::edit::{Write, apply_writes};
    use sapphire_zone::terrain::tile::{Control, HEADER_LEN, MAX_SIDE, TileFile};

    let mut tile = TileFile::filled(MAX_SIDE, Control::default(), [255; 4], 0, [0, 0]);
    for (at, height) in tile.heights.iter_mut().enumerate() {
        *height = (at % 65_521) as u16;
    }
    for (at, tint) in tile.tint.iter_mut().enumerate() {
        *tint = [at as u8, (at >> 8) as u8, (at >> 16) as u8, 255];
    }
    for (at, cover) in tile.cover.iter_mut().enumerate() {
        *cover = [at as u8, 7];
    }
    let bytes = tile.to_bytes();
    assert!(bytes.len() > 3 * MAX_FRAME, "{} bytes", bytes.len());
    let runs = sapphire_editor::terrain::whole_runs(&bytes);
    assert!(
        runs.iter().all(|run| (run.at - HEADER_LEN).is_multiple_of(4) && run.bytes.len() <= MAX_FRAME / 4)
    );
    let writes = runs.into_iter().map(|run| TileWrite { at: run.at as u32, bytes: run.bytes }).collect();
    let edit = TerrainEdit {
        zone: AssetId::from_text("7e44a1b0-0000-4000-8000-0000000000c1"),
        side: MAX_SIDE,
        tiles: vec![TileWrites { cell: [0, 0], writes }],
    };
    let parts = edit.split(MAX_FRAME / 2);
    assert!(parts.len() > 3, "{} parts", parts.len());
    let mut game = TileFile::filled(MAX_SIDE, Control::default(), [0; 4], 9, [0, 0]);
    for part in &parts {
        assert!(part.bytes() <= MAX_FRAME / 2, "a part of {} bytes", part.bytes());
        for tile in &part.tiles {
            let writes: Vec<Write> = tile
                .writes
                .iter()
                .map(|write| Write { at: write.at as usize, bytes: write.bytes.clone() })
                .collect();
            apply_writes(&mut game, &writes).unwrap_or_else(|error| panic!("{error}"));
        }
    }
    assert!(game == tile, "laid in order, the parts make the tile");
}

/// What's saved and cooked while a game starts waits for it to say where it listens, and goes then, its answers
/// kept; once it listens, a cook's pack goes as it lands, each part of a pack by its own name.
#[test]
fn what_a_starting_game_missed_reaches_it_once_it_listens() {
    let dir = TestDir::new("held");
    let device = FakeGame::start();
    let id = AssetId::from_bytes([7; 16]);
    let asset = PackAsset::encode(id, AssetKind::Rig, Codec::Lz4, b"a rig", Vec::new(), 3).expect("an asset");
    let pack = dir.0.join("shared.1.spack");
    fs::write(&pack, write_pack(vec![asset]).expect("a pack")).expect("written");
    let mut editor = editor_with_an_edit(&dir.0);
    editor.cook_with(Box::new(Wrote(vec![pack])));
    editor.play_with(Box::new(StandIn(format!("runs {}", dir.0.display()))));
    editor.run(Command::PlayInGame(zone())).expect("it plays");
    first_beat(&dir.0);

    // Saved while it starts: the moves as text, and the cook's pack.
    editor.run(Command::Save).expect("saved");
    let saved = fs::read_to_string(dir.0.join("slice.moves.ron")).expect("saved text");
    editor.run(Command::Undo).expect("an unsaved undo");
    assert_ne!(editor.current().expect("the slice").text(), saved);
    for _ in 0..20 {
        editor.poll(0.0);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(device.seen().is_empty(), "nowhere to go yet");

    // It says where it listens: both go, and the device pane has their answers.
    let folder = editor.game().expect("playing").log_path().parent().expect("its folder").to_owned();
    fs::write(folder.join("link.address"), device.address.to_string()).expect("the address");
    poll_until(&mut editor, "both answered", |editor| {
        matches!(editor.link().answer("slice.moves.ron"), Some(Pushed::Took { .. }))
            && matches!(editor.link().answer("shared.1"), Some(Pushed::Took { .. }))
    });
    let mut seen = device.seen();
    seen.sort();
    assert_eq!(seen, ["shared.1", "slice.moves.ron"]);
    assert_eq!(device.texts(), [saved]);
    editor.run(Command::Redo).expect("back to the saved window");

    // Listening now, a cook that lands sends its pack at once.
    editor
        .run(Command::SetWindow {
            entry: sapphire_editor::edits::EntryRef {
                mv: 0,
                track: sapphire_editor::edits::Track::Hitboxes,
                index: 0,
            },
            from: 9,
            to: 4,
        })
        .expect("another edit");
    editor.run(Command::Save).expect("saved");
    poll_until(&mut editor, "the second pack", |_| {
        device.seen().iter().filter(|name| *name == "shared.1").count() == 2
    });
}

#[test]
fn the_last_save_before_close_reaches_a_starting_game() {
    let dir = TestDir::new("closed");
    let device = FakeGame::start();
    let mut editor = editor_with_an_edit(&dir.0);
    editor.play_with(Box::new(StandIn(format!("runs {}", dir.0.display()))));
    editor.run(Command::PlayInGame(zone())).expect("it plays");
    editor.run(Command::Save).expect("first save");
    editor.run(Command::Undo).expect("undo");
    editor.run(Command::Save).expect("second save");
    editor.run(Command::Close).expect("closed");
    assert!(editor.current().is_none());

    let log = editor.game().expect("playing").log_path();
    let folder = log.parent().expect("its folder");
    fs::write(folder.join("link.address"), device.address.to_string()).expect("the address");
    poll_until(&mut editor, "the last save", |editor| {
        editor.link().answer("slice.moves.ron").is_some() && !editor.link().is_waiting()
    });
    assert_eq!(device.texts(), [SLICE]);
}

#[test]
fn a_script_stops_on_failed_asset_reloads_and_can_retry_on_the_same_link() {
    use sapphire_livelink::protocol::{AssetFailure, AssetGeneration};

    let dir = TestDir::new("failed_assets");
    let device = FakeGame::start();
    let id = AssetId::from_bytes([7; 16]);
    let other = AssetId::from_bytes([8; 16]);
    let asset = PackAsset::encode(id, AssetKind::Rig, Codec::Lz4, b"a rig", Vec::new(), 3).expect("an asset");
    let pack = dir.0.join("shared.spack");
    fs::write(&pack, write_pack(vec![asset]).expect("a pack")).expect("written");
    let mut editor = editor_with_an_edit(&dir.0);
    editor.cook_with(Box::new(Wrote(vec![pack])));
    play_hills(&mut editor, &dir.0, &device);
    *device.pack_answer.lock().expect("pack answer") = PackOutcome {
        mounted: true,
        changed: 2,
        reloaded: vec![AssetGeneration { id: other, kind: AssetKind::Rig, generation: 2 }],
        failed: vec![AssetFailure { id, kind: AssetKind::Rig, error: "invalid rig".into() }],
        ..PackOutcome::default()
    };
    let error =
        editor.run_script(&Script::new(vec![Command::Save, Command::Close])).expect_err("failed reload");
    assert_eq!(error.index, 1);
    for expected in ["shared", &id.to_string(), "Rig", "invalid rig"] {
        assert!(error.why.contains(expected), "{}", error.why);
    }
    assert!(editor.current().is_some());
    assert!(matches!(editor.link().answer("shared"), Some(Pushed::ReloadFailed(_))));
    device.pack_answer.lock().expect("pack answer").failed.clear();
    editor.run_script(&Script::new(vec![Command::Undo, Command::Save])).expect("retry");
    assert!(matches!(editor.link().answer("shared"), Some(Pushed::Took { .. })));
}

#[test]
fn explicit_push_checks_each_reply_in_both_script_languages() {
    let dir = TestDir::new("explicit");
    let device = FakeGame::start();
    let mut editor = editor_with_an_edit(&dir.0);
    play_hills(&mut editor, &dir.0, &device);
    let edited = editor.current().expect("the slice").text().to_owned();
    editor.run_script(&Script::new(vec![Command::Push])).expect("accepted");
    assert_eq!(device.texts(), std::slice::from_ref(&edited));
    device.refuse_documents.store(true, Ordering::Relaxed);
    let commands = Script::new(vec![Command::Push, Command::Undo]);
    let refused = editor.run_script(&commands).expect_err("refused");
    assert_eq!(refused.index, 1);
    assert!(refused.why.contains("slice.moves.ron") && refused.why.contains("bad moves"), "{}", refused.why);
    let script = dir.0.join("push.edit.luau");
    fs::write(&script, "editor.run(\"Push\")\neditor.run(\"Undo\")").expect("script");
    let why = editor.run_luau(&script).expect_err("refused");
    assert!(why.contains("slice.moves.ron") && why.contains("bad moves"), "{why}");
    device.refuse_documents.store(false, Ordering::Relaxed);
    editor.run_script(&Script::new(vec![Command::Push])).expect("accepted again");
    drop(device);
    let error = editor.run_script(&commands).expect_err("the game disconnected");
    assert_eq!(error.index, 1);
    assert!(error.why.contains("slice.moves.ron"), "{}", error.why);
    assert_eq!(editor.current().expect("the slice").text(), edited);
}

/// Another Play ends the game playing; one that can't start leaves the link where it was before either; the
/// editor's drop ends a game; and a game whose standard input ends goes by itself.
#[test]
fn a_game_goes_with_another_play_the_editor_or_its_input() {
    let dir = TestDir::new("replaced");
    let (first, second) = (dir.0.join("first"), dir.0.join("second"));
    fs::create_dir_all(&first).expect("a folder");
    fs::create_dir_all(&second).expect("a folder");
    let mut editor = editor_with_an_edit(&dir.0);
    editor.play_with(Box::new(StandIn(format!("runs {}", first.display()))));
    editor.run(Command::PlayInGame(zone())).expect("it plays");
    first_beat(&first);
    editor.play_with(Box::new(StandIn(format!("runs {}", second.display()))));
    editor.run(Command::PlayInGame(zone())).expect("another plays");
    first_beat(&second);
    assert!(beat_stopped(&first), "the first game is gone");

    editor.play_with(Box::new(NoGame));
    assert!(editor.run(Command::PlayInGame(zone())).is_err(), "nothing to start");
    assert!(editor.game().is_none() && beat_stopped(&second), "the second game is gone too");
    assert_eq!(editor.link().address(), Some("127.0.0.1:9".parse().expect("an address")), "the link's back");

    let third = dir.0.join("third");
    fs::create_dir_all(&third).expect("a folder");
    editor.play_with(Box::new(StandIn(format!("runs {}", third.display()))));
    editor.run(Command::PlayInGame(zone())).expect("it plays");
    first_beat(&third);
    drop(editor);
    assert!(beat_stopped(&third), "the editor's drop ends its game");

    let fourth = dir.0.join("fourth");
    fs::create_dir_all(&fourth).expect("a folder");
    let mut game = Game::start(&StandIn(format!("runs {}", fourth.display())), zone()).expect("it plays");
    first_beat(&fourth);
    clean_exit_on_eof(&mut game, PATIENCE).expect("clean EOF");
}

fn clean_exit_on_eof(game: &mut Game, limit: Duration) -> Result<(), String> {
    let status = |game: &mut Game| game.try_status().map_err(|error| error.to_string());
    if let Some(early) = status(game)? {
        return Err(format!("exited before EOF with {early}"));
    }
    let waited = Stopwatch::start();
    game.close_input();
    while waited.elapsed() < limit {
        if let Some(exit) = status(game)? {
            return if exit.success() { Ok(()) } else { Err(format!("failed after EOF with {exit}")) };
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Err("the game ran on with no input".to_owned())
}

#[test]
fn clean_eof_requires_a_live_child_and_a_prompt_successful_exit() {
    let start = |how: &str| Game::start(&StandIn(how.to_owned()), zone()).expect("child");
    let mut early = start("early");
    let waited = Stopwatch::start();
    while early.try_status().expect("status").is_none() {
        assert!(waited.elapsed() < PATIENCE, "never exited");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(clean_exit_on_eof(&mut early, PATIENCE).expect_err("early").contains("before EOF"));
    assert!(
        clean_exit_on_eof(&mut start("failed-eof"), PATIENCE)
            .expect_err("failure")
            .contains("failed after EOF")
    );
    assert!(
        clean_exit_on_eof(&mut start("hang"), Duration::from_millis(30))
            .expect_err("timeout")
            .contains("ran on")
    );
}

#[test]
fn window_stop_keeps_drawing_while_the_recording_finishes() {
    let dir = TestDir::new("save_recording");
    let mut editor = editor_with_an_edit(&dir.0);
    editor.play_with(Box::new(StandIn(format!("record {}", dir.0.display()))));
    let keep = dir.0.join("kept.sreplay");
    let play = Command::PlayInGame(GameTarget::Scenario {
        name: "duel".to_owned(),
        script: "attempts".to_owned(),
        keep: Some(keep.clone()),
    });
    editor.run(play.clone()).unwrap();
    let ctx = egui::Context::default();
    let draw = |editor: &mut Editor| {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| editor.ui(ui));
        output.textures_delta.clear();
    };
    editor.ask(Command::StopGame);
    draw(&mut editor);
    assert_eq!(first_beat(&dir.0), "saving");
    draw(&mut editor);
    assert!(editor.game().is_none() && !keep.exists());
    assert_eq!(editor.notice().unwrap().text, "saving the game recording");
    fs::write(dir.0.join("release"), b"").unwrap();
    let started = Stopwatch::start();
    while !editor.notice().unwrap().text.contains("recording kept at") {
        assert!(started.elapsed() < PATIENCE, "{:?}", editor.notice());
        editor.poll(started.elapsed().as_secs_f64());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(fs::read(&keep).unwrap(), b"finished");
    fs::remove_file(&keep).unwrap();
    editor.run(play).unwrap();
    editor.run(Command::StopGame).unwrap();
    assert_eq!(fs::read(&keep).unwrap(), b"finished", "headless Stop remains synchronous");
}

/// Play starts beside an old refusal when nothing cooks, so waiting for a recording to save mustn't change that.
#[test]
fn play_after_a_recording_starts_beside_an_old_refusal() {
    let dir = TestDir::new("replay");
    let mut editor = editor_with_an_edit(&dir.0);
    editor.cook_with(Box::new(Publish { landed: Arc::default(), ready: true, refuse: true }));
    editor.run(Command::Save).expect("save");
    editor.finish_cooks();
    assert!(editor.cook_refusal().is_some());
    editor.play_with(Box::new(StandIn(format!("record {}", dir.0.display()))));
    let play = Command::PlayInGame(GameTarget::Scenario {
        name: "duel".to_owned(),
        script: "attempts".to_owned(),
        keep: Some(dir.0.join("kept.sreplay")),
    });
    let ctx = egui::Context::default();
    let ask = |editor: &mut Editor, command: Command| {
        editor.ask(command);
        ctx.run_ui(egui::RawInput::default(), |ui| editor.ui(ui)).textures_delta.clear();
    };
    ask(&mut editor, play.clone());
    assert!(editor.game().is_some(), "{:?}", editor.notice());
    ask(&mut editor, Command::StopGame);
    ask(&mut editor, play);
    assert!(editor.game().is_none(), "the first recording is still being saved");
    fs::write(dir.0.join("release"), b"").expect("release");
    let started = Stopwatch::start();
    while editor.game().is_none() {
        let notice = editor.notice();
        assert!(started.elapsed() < PATIENCE && !notice.is_some_and(|notice| notice.trouble), "{notice:?}");
        editor.poll(started.elapsed().as_secs_f64());
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn stop_kills_the_game_and_gives_the_link_back() {
    let dir = TestDir::new("stop");
    let mut editor = editor_with_an_edit(&dir.0);
    editor.play_with(Box::new(StandIn(format!("runs {}", dir.0.display()))));
    editor.run(Command::PlayInGame(zone())).expect("it plays");
    assert!(editor.game().is_some());
    assert_eq!(editor.link().address(), None, "nobody, until the game says where it listens");
    let beat = dir.0.join("beat");
    let waited = Stopwatch::start();
    while !beat.exists() {
        assert!(waited.elapsed() < PATIENCE, "the game never beat");
        std::thread::sleep(Duration::from_millis(10));
    }

    editor.run(Command::StopGame).expect("it stops");
    assert!(editor.game().is_none() && editor.game_died().is_none());
    assert_eq!(editor.link().address(), Some("127.0.0.1:9".parse().expect("an address")), "the link's back");
    // Gone, not just let go: its beat stops.
    let last = fs::read_to_string(&beat).expect("a beat");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(fs::read_to_string(&beat).expect("a beat"), last, "nothing beats after Stop");
    assert!(editor.run(Command::StopGame).is_err(), "nothing left to stop");
    assert!(editor.current().expect("the slice").is_dirty(), "the edit is still there");
}

#[test]
fn a_game_that_dies_shows_its_log_and_loses_nothing() {
    let dir = TestDir::new("dies");
    let mut editor = editor_with_an_edit(&dir.0);
    let path = dir.0.join("slice.moves.ron");
    let text = editor.current().expect("the slice").text().to_owned();
    let undo = editor.current().expect("the slice").undo_label().map(str::to_owned);
    let journal = journal_of(&dir.0);
    editor.play_with(Box::new(StandIn("dies".to_owned())));
    editor.run(Command::PlayInGame(zone())).expect("it plays");
    let waited = Stopwatch::start();
    while editor.game_died().is_none() {
        assert!(waited.elapsed() < PATIENCE, "the game never died");
        editor.poll(waited.elapsed().as_secs_f64());
        std::thread::sleep(Duration::from_millis(10));
    }

    let died = editor.game_died().expect("it died");
    assert!(died.status.contains('3'), "{}", died.status);
    assert!(died.log.iter().any(|line| line.contains("about to fail on purpose")), "{:?}", died.log);
    assert!(fs::read_to_string(&died.log_path).expect("its whole log").contains("loading the zone"));
    assert!(editor.game().is_none());
    assert!(
        editor.notice().is_some_and(|notice| notice.trouble && notice.text.contains("stopped by itself"))
    );
    // Nothing of the editor's moved: the text, its undo, its file and its journal.
    let current = editor.current().expect("the slice");
    assert_eq!(current.text(), text);
    assert!(current.is_dirty());
    assert_eq!(current.undo_label().map(str::to_owned), undo);
    assert_eq!(fs::read_to_string(&path).expect("the file"), SLICE, "nothing saved");
    assert_eq!(journal_of(&dir.0), journal, "the journal kept what it had, byte for byte");
    editor.run(Command::Undo).expect("undo still works");
    assert_eq!(editor.current().expect("the slice").text(), SLICE);

    // A script that plays a game that dies stops there, saying so with its log.
    editor.play_with(Box::new(StandIn("dies".to_owned())));
    let script = Script::new(vec![Command::PlayInGame(zone()), Command::Save]);
    let refused = editor.run_script(&script).expect_err("the game died");
    assert_eq!(refused.index, 1);
    assert!(refused.why.contains("about to fail on purpose"), "{}", refused.why);
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn sandbox_binary() -> PathBuf {
    env::var_os("SAPPHIRE_SANDBOX").map_or_else(
        || {
            let profile = if cfg!(debug_assertions) { "debug" } else { "release" };
            let target = Path::new(env!("CARGO_TARGET_TMPDIR")).parent().expect("the target folder");
            target.join(profile).join(format!("sapphire_sandbox{}", env::consts::EXE_SUFFIX))
        },
        PathBuf::from,
    )
}

/// The session: the arena's fight played in the game, then a graph's, a cue table's and an effect's edit saved, each a
/// command as a person's buttons run them.
const SESSION: &str = r#"(version: 1, commands: [
    PlayInGame(Arena(script: "attempts")),
    Open("character.animgraph.ron"), SetProperty(path: "smoothing", value: "4.5"), Save,
    Open("default_cues.ron"), SetProperty(path: "rows[1].shake?.strength", value: "1.5"), Save,
    Open("default_effects.ron"), SetProperty(path: "effects[0].emitters[0].lifetime[1]", value: "0.12"), Save,
])"#;

/// What the in-process run can't show, a game shows: each of a graph, a cue table and an effect, edited by a script
/// with no window, reaches the running game, which says it took each and counts its edit, and draws a frame after
/// them that a tool's `link capture` takes. The editor's own run plays moves alone ([`sapphire_editor::play`]), so
/// none of these could reach it. Stop leaves no game.
#[test]
#[ignore = "needs a dev sandbox, a GPU and cooked content"]
fn a_scripted_session_reaches_the_running_game() {
    let cook = repo().join("target/content/desktop");
    assert!(
        cook.join("release.smanifest").is_file(),
        "no desktop cook at {}: `cargo xtask content` makes one",
        cook.display()
    );
    let binary = sandbox_binary();
    assert!(
        binary.is_file(),
        "no dev sandbox at {}: cargo build -p sapphire_sandbox --features dev",
        binary.display()
    );
    let dir = TestDir::new("session");
    for (name, text) in
        [("character.animgraph.ron", GRAPH), ("default_cues.ron", CUES), ("default_effects.ron", EFFECTS)]
    {
        fs::write(dir.0.join(name), text).expect("a document");
    }
    let script_path = dir.0.join("session.commands.ron");
    fs::write(&script_path, SESSION).expect("the script");
    let script = Script::read(&script_path).expect("reads");
    let mut editor = Editor::new(Options {
        file: None,
        content: Some(cook.clone()),
        link: Some("127.0.0.1:9".parse().expect("an address")),
        pipeline: None,
        game: Some(binary.clone()),
    });
    let ran = Stopwatch::start();
    if let Err(error) = editor.run_script(&script) {
        let log = editor.game().map(|game| fs::read_to_string(game.log_path()).unwrap_or_default());
        panic!("{error}\n{}", log.unwrap_or_default());
    }
    eprintln!("the session ran in {:?}", ran.elapsed());

    // What the game says now, asked afresh: each file is listed with the edit it took.
    let address = editor.link().address().expect("the game's address");
    let device = Client::connect(address).and_then(|mut client| client.status()).expect("a status");
    for (file, owner) in [
        ("character.animgraph.ron", "graph"),
        ("default_cues.ron", "cue"),
        ("default_effects.ron", "effects"),
    ] {
        match editor.link().answer(file) {
            Some(Pushed::Took { owner: took, .. }) => assert!(took.contains(owner), "{file}: {took}"),
            other => panic!("{file}: {other:?}"),
        }
        let taken = device.documents.iter().find(|document| document.source.ends_with(file));
        assert!(taken.is_some_and(|document| document.edits >= 1), "{file}: {:?}", device.documents);
    }

    // A tool reaches the same game at the address it said, and takes a frame drawn after every edit.
    let capture = Client::connect(address).and_then(|mut client| client.capture()).expect("a capture");
    assert!(capture.png.starts_with(b"\x89PNG"), "a PNG");
    eprintln!("captured {}x{} at {address}", capture.width, capture.height);

    let pid = editor.game().expect("playing").id();
    editor.run(Command::StopGame).expect("it stops");
    assert!(editor.game().is_none());
    assert!(Client::connect(address).is_err(), "nothing listens where the game did (process {pid})");

    // The game goes by itself when its standard input ends, as it does when the editor's process dies unwound.
    let mut game =
        Game::start(&Sandbox::new(binary, Some(cook)), GameTarget::Arena { script: "attempts".to_owned() })
            .expect("it plays");
    let waited = Stopwatch::start();
    while game.address().is_none() {
        assert!(waited.elapsed() < PATIENCE * 5, "the game never listened");
        assert!(game.poll().is_none(), "the game died starting");
        std::thread::sleep(Duration::from_millis(20));
    }
    clean_exit_on_eof(&mut game, PATIENCE).unwrap_or_else(|why| {
        panic!("{why}\n{}", fs::read_to_string(game.log_path()).unwrap_or_default());
    });
}

/// The effects pane's Fire in a fight (M6 T14): with no game playing it starts the arena's fight on the script it
/// names, and the library's text as edited, unsaved, reaches the game once it listens, by its file name.
#[test]
fn fire_in_a_fight_plays_the_arena_and_sends_the_library_as_edited() {
    let dir = TestDir::new("fire");
    let device = FakeGame::start();
    let path = dir.0.join("default_effects.ron");
    fs::write(&path, EFFECTS).expect("a library");
    let mut editor = Editor::new(Options {
        file: Some(path.clone()),
        content: Some(dir.0.join("no cook here")),
        link: Some("127.0.0.1:9".parse().expect("an address")),
        pipeline: None,
        game: None,
    });
    let edit = Command::MoveCurveKey {
        curve: "effects[0].emitters[0].size".to_owned(),
        key: 1,
        at: 0.3,
        value: vec![0.2],
    };
    editor.run(edit).expect("an edit");
    let edited = editor.current().expect("the library").text().to_owned();
    assert_ne!(edited, EFFECTS);
    editor.play_with(Box::new(StandIn(format!("runs {}", dir.0.display()))));
    editor.run(Command::FireInFight("attempts".to_owned())).expect("it fires");
    editor.run(Command::Undo).expect("another edit before the game listens");
    assert_eq!(
        editor.game().expect("playing").target(),
        &GameTarget::Arena { script: "attempts".to_owned() }
    );
    first_beat(&dir.0);
    assert!(device.seen().is_empty(), "held until it listens");

    let folder = editor.game().expect("playing").log_path().parent().expect("its folder").to_owned();
    fs::write(folder.join("link.address"), device.address.to_string()).expect("the address");
    poll_until(&mut editor, "the library answered", |editor| {
        matches!(editor.link().answer("default_effects.ron"), Some(Pushed::Took { .. }))
    });
    assert_eq!(device.seen(), ["default_effects.ron"]);
    assert_eq!(device.texts(), std::slice::from_ref(&edited), "the text as edited");
    assert_eq!(fs::read_to_string(&path).expect("the file"), EFFECTS, "sent as edited, not saved");

    // Fired again with the game playing, it sends again to the same game.
    let id = editor.game().expect("playing").id();
    editor.run(Command::FireInFight("attempts".to_owned())).expect("it fires again");
    poll_until(&mut editor, "the second push", |_| device.seen().len() == 2);
    assert_eq!(editor.game().expect("still playing").id(), id);
}

/// "Fire in a fight" with a scenario's fight playing (M6 T14) sends the library to that game, which takes it as
/// the arena's does, rather than starting another.
#[test]
fn fire_in_a_fight_sends_to_a_scenarios_fight_playing() {
    let dir = TestDir::new("fire_scenario");
    let device = FakeGame::start();
    let path = dir.0.join("default_effects.ron");
    fs::write(&path, EFFECTS).expect("a library");
    let mut editor = Editor::new(Options {
        file: Some(path),
        content: Some(dir.0.join("no cook here")),
        link: Some("127.0.0.1:9".parse().expect("an address")),
        pipeline: None,
        game: None,
    });
    editor.play_with(Box::new(StandIn(format!("runs {}", dir.0.display()))));
    let scenario =
        GameTarget::Scenario { name: "duel".to_owned(), script: "attempts".to_owned(), keep: None };
    editor.run(Command::PlayInGame(scenario.clone())).expect("it plays");
    let id = editor.game().expect("playing").id();
    first_beat(&dir.0);
    let folder = editor.game().expect("playing").log_path().parent().expect("its folder").to_owned();
    fs::write(folder.join("link.address"), device.address.to_string()).expect("the address");
    editor.run(Command::FireInFight("attempts".to_owned())).expect("it fires");
    poll_until(&mut editor, "the library answered", |editor| {
        matches!(editor.link().answer("default_effects.ron"), Some(Pushed::Took { .. }))
    });
    assert_eq!(device.seen(), ["default_effects.ron"]);
    assert_eq!(editor.game().expect("still playing").id(), id);
    assert_eq!(editor.game().expect("playing").target(), &scenario);
}

/// "Fire in a fight" sends nothing a game would refuse or couldn't fight with (M6 T14): with a game playing a zone,
/// which has no fight, it's refused and the zone plays on; a library whose text doesn't read is refused with why,
/// before anything starts.
#[test]
fn fire_in_a_fight_refuses_a_game_with_no_fight_and_a_library_that_doesnt_read() {
    let dir = TestDir::new("fire_refused");
    let path = dir.0.join("default_effects.ron");
    fs::write(&path, EFFECTS).expect("a library");
    let mut editor = Editor::new(Options {
        file: Some(path.clone()),
        content: Some(dir.0.join("no cook here")),
        link: Some("127.0.0.1:9".parse().expect("an address")),
        pipeline: None,
        game: None,
    });
    editor.play_with(Box::new(StandIn(format!("runs {}", dir.0.display()))));
    editor.run(Command::PlayInGame(zone())).expect("it plays");
    let id = editor.game().expect("playing").id();
    let why = editor.run(Command::FireInFight("attempts".to_owned())).expect_err("no fight");
    assert!(why.contains("zone lantern_ward"), "{why}");
    assert_eq!(editor.game().expect("still playing").id(), id);
    assert_eq!(editor.game().expect("playing").target(), &zone());
    editor.run(Command::StopGame).expect("stopped");

    // Someone else's save that doesn't read, taken: the document keeps its last reading, but its text doesn't read.
    fs::write(&path, EFFECTS.replacen("effects: [", "effects: [[", 1)).expect("broken");
    let waited = Stopwatch::start();
    while !editor.current().expect("the library").text().contains("effects: [[") {
        assert!(waited.elapsed() < PATIENCE, "never took the file");
        editor.poll(waited.elapsed().as_secs_f64());
        let _ = editor.run(Command::TakeFile);
        std::thread::sleep(Duration::from_millis(10));
    }
    let why = editor.run(Command::FireInFight("attempts".to_owned())).expect_err("doesn't read");
    assert!(why.contains("doesn't read, so it isn't sent"), "{why}");
    assert!(editor.game().is_none(), "nothing started");
}
