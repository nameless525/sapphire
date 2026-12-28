//! A zone from nothing (M6 T21, exit test 9): `walks/zone_from_nothing.commands.ron` run headless in a scratch
//! repository holding only the proving ground's prefabs makes every document of `content/zones/editor_zone/`
//! (its probe grid too, M6 T21b) and the scenario `editor-zone`, byte for byte as they're committed, writes nothing
//! else but the recording it keeps, and undo takes the zone and its grid back to their blanks' bytes and then to no
//! file at all. Its cook is a stand-in
//! that cooks nothing and its game a stand-in that writes the committed recording after a delay, so
//! it needs no pipeline, sandbox or GPU; the run on the real ones is docs/m6-exit-run.md's "Exit test 9".
//!
//! `New`'s own refusals (a path something's at, a name that isn't the kind's, an ID that's taken, a kind there
//! isn't) and a session recording `New` as `NewAs` are here too.
//!
//! After an intended change to the script or a kind's blank: `SAPPHIRE_UPDATE_EDITOR_ZONE=1 cargo test -p
//! sapphire_editor --test zone_from_nothing` writes what the run made into the repository, to commit.

use std::io::Read as _;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use std::{env, fs};

use sapphire_assets::MemoryPackSource;
use sapphire_colliders::{ColliderDocument, ColliderShape};
use sapphire_document::Kind;
use sapphire_editor::cli::cook_verdict;
use sapphire_editor::commands::{Command, Script};
use sapphire_editor::cook::{CookRefusal, Cooked, Runner, Running};
use sapphire_editor::game::{Game, GameTarget, Launcher};
use sapphire_editor::{Editor, Options};
use sapphire_gameplay::replay::{
    ARCHITECTURE, ChecksumFile, Player, Recorder, Replay, SCENARIOS, checksums_file_name,
};
use sapphire_livelink::protocol::{DeviceStatus, PackOutcome, ReplyBody};
use sapphire_livelink::{LinkMode, LiveLink, LivePacks, Push};
use sapphire_zone::{ProbeGridDocument, ZoneDocument};

/// The folder for the stand-in game and its optional live link address file.
const STAND_IN: &str = "SAPPHIRE_EDITOR_ZONE_STAND_IN_GAME";
/// Writes what the run made into the repository.
const UPDATE: &str = "SAPPHIRE_UPDATE_EDITOR_ZONE";
/// What the stand-in game records.
const RECORDING: &[u8] = include_bytes!("../../../tests/replays/editor-zone.sreplay");
/// The script, from the repository's root.
const SCRIPT: &str = "tools/sapphire_editor/walks/zone_from_nothing.commands.ron";
/// What the script makes, from the repository's root: its folder, and the scenario.
const ZONE_FOLDER: &str = "content/zones/editor_zone";
const SCENARIO: &str = "content/scenarios/editor-zone.scenario.ron";
/// The prefabs it places, from the repository's root.
const PREFABS: &str = "content/zones/proving_ground/prefabs";
/// Where it keeps the game's recording, from the repository's root.
const KEPT: &str = "target/editor_zone/play.sreplay";

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).expect("the workspace").to_owned()
}

/// A scratch repository of the test's own, gone when it ends: a `Cargo.toml`, the prefabs and the script.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir =
            env::temp_dir().join(format!("sapphire_editor_zone_{name}_{}_{unique}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("content")).expect("its content");
        // Canonical, as the document set names what it finds (the temporary folder is a link on macOS).
        let dir = dir.canonicalize().expect("there");
        fs::write(dir.join("Cargo.toml"), "").expect("a workspace's mark");
        Self(dir)
    }

    fn with_prefabs_and_script(name: &str) -> Self {
        let scratch = Self::new(name);
        fs::create_dir_all(scratch.0.join(PREFABS)).expect("the prefabs' folder");
        for entry in fs::read_dir(repository().join(PREFABS)).expect("the prefabs") {
            let path = entry.expect("an entry").path();
            let to = scratch.0.join(PREFABS).join(path.file_name().expect("a name"));
            fs::copy(&path, to).expect("copied");
        }
        let script = scratch.0.join(SCRIPT);
        fs::create_dir_all(script.parent().expect("its folder")).expect("the walks' folder");
        fs::copy(repository().join(SCRIPT), script).expect("copied");
        scratch
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A cook that cooks nothing, and lands at once.
#[derive(Debug)]
struct NoCook;

impl Runner for NoCook {
    fn reads(&self, _: &Path) -> bool {
        true
    }

    fn start(&mut self, _: bool) -> Result<Option<Box<dyn Running>>, CookRefusal> {
        Ok(Some(Box::new(NoCook)))
    }
}

impl Running for NoCook {
    fn finish(&mut self, _: bool) -> Option<Result<Cooked, CookRefusal>> {
        Some(Ok(Cooked { packs: Vec::new(), files: Vec::new() }))
    }
}

/// A stand-in cook that refuses every cook, naming a source and a field, as the pipeline's refusal does.
#[derive(Debug)]
struct Refuses;

impl Runner for Refuses {
    fn reads(&self, _: &Path) -> bool {
        true
    }

    fn start(&mut self, _: bool) -> Result<Option<Box<dyn Running>>, CookRefusal> {
        Ok(Some(Box::new(Refuses)))
    }
}

impl Running for Refuses {
    fn finish(&mut self, _: bool) -> Option<Result<Cooked, CookRefusal>> {
        Some(Err(CookRefusal {
            source: Some(PathBuf::from("content/zones/made/made.zone.ron")),
            field: Some("navigation".to_owned()),
            message: "the navmesh holds no spawner".to_owned(),
            place: None,
            further: Vec::new(),
        }))
    }
}

/// Finite runs exit after writing. Interactive runs take live pushes and keep a partial run at EOF.
#[test]
fn stand_in_game() {
    let Some(folder) = env::var_os(STAND_IN).map(PathBuf::from) else { return };
    let Some(address_file) = env::var_os("SAPPHIRE_EDITOR_ZONE_LINK") else {
        // A finite recording runs to completion on its own, even after a slow startup.
        std::thread::sleep(Duration::from_millis(50));
        fs::write(folder.join("play.sreplay"), RECORDING).unwrap();
        return;
    };
    std::thread::spawn(move || {
        let mut buffer = [0_u8; 64];
        while matches!(std::io::stdin().read(&mut buffer), Ok(read) if read > 0) {}
        fs::write(folder.join("play.sreplay"), b"partial").expect("the recording");
        std::process::exit(0);
    });
    let packs = Arc::new(LivePacks::new(MemoryPackSource::new()));
    let link =
        LiveLink::start(LinkMode::Listen(SocketAddr::from(([127, 0, 0, 1], 0))), packs).expect("a link");
    fs::write(address_file, link.address().to_string()).expect("the address");
    loop {
        match link.poll() {
            Some(Push::Status { reply }) => reply.reply(ReplyBody::Status(DeviceStatus::default())),
            Some(Push::Document { reply, .. }) => {
                reply.reply(ReplyBody::DocumentApplied { owner: "zone".to_owned() });
            }
            Some(Push::Pack { reply, .. }) => reply.reply(ReplyBody::PackApplied(PackOutcome::default())),
            Some(_) => {}
            None => std::thread::sleep(Duration::from_millis(2)),
        }
    }
}

/// Starts [`stand_in_game`] as the game.
#[derive(Debug)]
struct StandIn;

impl Launcher for StandIn {
    fn command(&self, target: &GameTarget, link: &Path, folder: &Path) -> Result<Process, String> {
        let mut command = Process::new(env::current_exe().map_err(|error| error.to_string())?);
        command.args(["stand_in_game", "--exact", "--nocapture", "--test-threads=1"]).env(STAND_IN, folder);
        if !matches!(target, GameTarget::Record { .. }) {
            command.env("SAPPHIRE_EDITOR_ZONE_LINK", link);
        }
        Ok(command)
    }
}

#[test]
fn a_child_that_needs_manual_stop_times_out_without_overwriting_a_partial_recording() {
    let scratch = Scratch::new("timeout");
    let path = scratch.0.join("kept.sreplay");
    let target = GameTarget::Scenario {
        name: "duel".to_owned(),
        script: "attempts".to_owned(),
        keep: Some(path.clone()),
    };
    let manual = Script::new(vec![Command::PlayInGame(target.clone()), Command::StopGame]);
    editor().run_script(&manual).unwrap();
    let stalled = Game::start(&StandIn, target).unwrap();
    let error = stalled.wait_and_keep(&path, Duration::ZERO).unwrap_err();
    assert!(error.contains("timed out") && error.contains("duel"), "{error}");
    assert_eq!(fs::read(path).unwrap(), b"partial");
}

/// An editor on nothing, under no roots, its cook and its game the stand-ins, its link pointed at a port nothing
/// listens on until the game says where it does.
fn editor() -> Editor {
    let mut editor = Editor::new(Options {
        file: None,
        content: Some(env::temp_dir().join("sapphire_editor_zone_no_cook")),
        link: Some("127.0.0.1:9".parse().expect("an address")),
        pipeline: None,
        game: None,
    });
    editor.cook_with(Box::new(NoCook));
    editor.play_with(Box::new(StandIn));
    // Not the repository the test runs in, whose committed zone holds the same IDs: `New` finds the scratch's.
    editor.documents_mut().set_roots(Vec::new());
    editor
}

/// Every file under `root`, from it, sorted.
fn files_under(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![root.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).expect("a folder") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                folders.push(path);
            } else {
                found.push(path.strip_prefix(root).expect("under it").to_owned());
            }
        }
    }
    found.sort();
    found
}

/// What a document's path says it is.
fn kind_of(path: &Path) -> Option<Kind> {
    Kind::of(path)
}

/// The script, run headless from nothing, makes the committed documents byte for byte and nothing else but its
/// recording; undo takes the zone and its probe grid back to their blanks' bytes, and once that's saved, to no file.
#[test]
fn the_script_makes_the_committed_zone_from_nothing() {
    let scratch = Scratch::with_prefabs_and_script("whole");
    let before = files_under(&scratch.0);
    let script = Script::read(&scratch.0.join(SCRIPT)).unwrap_or_else(|error| panic!("{error}"));
    let mut editor = editor();
    if let Err(error) = editor.run_script(&script) {
        panic!("{error}");
    }
    editor.finish_cooks();
    assert!(editor.game().is_none(), "stopped");

    // What it wrote: documents and their sidecars, and the recording it kept.
    let written: Vec<PathBuf> =
        files_under(&scratch.0).into_iter().filter(|path| !before.contains(path)).collect();
    let mut made = Vec::new();
    for path in &written {
        if path == Path::new(KEPT) {
            continue;
        }
        let document =
            path.to_str().and_then(|name| name.strip_suffix(".meta")).map_or(path.clone(), PathBuf::from);
        assert!(kind_of(&document).is_some(), "{} is no document or sidecar", path.display());
        assert!(written.contains(&document), "{}'s document", path.display());
        made.push(path.clone());
    }
    assert_eq!(fs::read(scratch.0.join(KEPT)).expect("the kept recording"), RECORDING);
    let kinds: Vec<Kind> = made.iter().filter_map(|path| kind_of(path)).collect();
    assert_eq!(made.len(), 10, "five documents and their sidecars: {made:?}");
    for kind in [Kind::Colliders, Kind::Encounter, Kind::Zone, Kind::ProbeGrid, Kind::Scenario] {
        assert!(kinds.contains(&kind), "a {kind:?}: {made:?}");
    }

    // Byte for byte the committed ones, and they're all there is of the zone.
    if env::var_os(UPDATE).is_some() {
        for path in &made {
            let to = repository().join(path);
            fs::create_dir_all(to.parent().expect("its folder")).expect("the folder");
            fs::copy(scratch.0.join(path), to).expect("written into the repository");
        }
    }
    for path in &made {
        let committed = fs::read(repository().join(path))
            .unwrap_or_else(|error| panic!("{}: {error}; {UPDATE}=1 writes it", path.display()));
        let fresh = fs::read(scratch.0.join(path)).expect("made");
        assert!(committed == fresh, "{} isn't what the script makes; {UPDATE}=1 writes it", path.display());
    }
    let committed: Vec<PathBuf> = files_under(&repository().join(ZONE_FOLDER))
        .into_iter()
        .map(|path| Path::new(ZONE_FOLDER).join(path))
        .collect();
    let fresh: Vec<PathBuf> = made.iter().filter(|path| path.starts_with(ZONE_FOLDER)).cloned().collect();
    assert_eq!(committed, fresh, "the committed zone's folder holds what the script makes and nothing else");
    assert!(made.contains(&PathBuf::from(SCENARIO)));

    // Exit test 9's list, read from what was made rather than held by bytes an update rewrites.
    let folder = scratch.0.join(ZONE_FOLDER);
    let read =
        |name: &str| fs::read_to_string(folder.join(name)).unwrap_or_else(|error| panic!("{name}: {error}"));
    let zone_made = ZoneDocument::from_ron(&read("editor_zone.zone.ron")).expect("the zone reads");
    let colliders =
        ColliderDocument::from_ron(&read("editor_zone.colliders.ron")).expect("the colliders read");
    assert!(!colliders.colliders.is_empty(), "colliders");
    assert!(zone_made.colliders.is_some(), "the zone names its colliders");
    let ground = colliders.colliders.iter().find(|entry| entry.name == "ground").expect("a ground");
    let ColliderShape::Box { half_extents } = &ground.shape else { panic!("the ground is a box") };
    let top = ground.position[1] + half_extents[1];
    assert_eq!(zone_made.placements.len(), 20, "twenty prefabs placed");
    for placement in &zone_made.placements {
        assert!(
            (placement.at[1] - top).abs() < 1e-6,
            "{} stands on the ground: {:?}",
            placement.id,
            placement.at
        );
    }
    for (what, count) in [
        ("a light", zone_made.lights.len()),
        ("a reflection probe", zone_made.reflections.len()),
        ("a spawner", zone_made.spawners.len()),
        ("a trigger", zone_made.triggers.len()),
        ("a checkpoint", zone_made.checkpoints.len()),
        ("an exit", zone_made.exits.len()),
    ] {
        assert!(count >= 1, "{what}");
    }
    assert_eq!(zone_made.encounters.len(), 1, "an encounter");
    // Its probe grid (M6 T21b): the zone names it by its sidecar's ID, and it sees the zone's cells, each a placement
    // stands in (the prefabs cook only into them), at the origin, every placement inside its box. That it cooks to a
    // `.sprobe` is the real cook's to show (docs/m6-exit-run.md, "Exit test 9").
    let grid_path = folder.join("editor_zone.probes.ron");
    let grid_id =
        sapphire_document::identity::read_id(&sapphire_document::identity::sidecar_path(&grid_path))
            .expect("the grid's sidecar");
    assert_eq!(zone_made.probes, Some(grid_id), "the zone names its probe grid");
    let grid: ProbeGridDocument =
        sapphire_serialize::from_ron(&read("editor_zone.probes.ron")).expect("the probe grid reads");
    let zone_id = sapphire_document::identity::read_id(&sapphire_document::identity::sidecar_path(
        &folder.join("editor_zone.zone.ron"),
    ))
    .expect("the zone's sidecar");
    let mut cells: Vec<_> = zone_made
        .placements
        .iter()
        .map(|placement| zone_made.grid.cell_of(placement.at))
        .map(|cell| zone_id.sub_asset(&format!("cell/{}/{}", cell.x, cell.z)))
        .collect();
    cells.sort();
    cells.dedup();
    let mut seen: Vec<_> = grid.meshes.iter().map(|placed| placed.mesh).collect();
    seen.sort();
    assert_eq!(seen, cells, "the grid sees every cell a prefab stands in, once");
    assert!(
        grid.meshes.iter().all(|placed| placed.translation == [0.0; 3] && placed.yaw == 0.0),
        "at the origin"
    );
    for at in zone_made.placements.iter().map(|placement| placement.at) {
        assert!(
            (0..3).all(|axis| (grid.bounds.min[axis]..grid.bounds.max[axis]).contains(&at[axis])),
            "{at:?}"
        );
    }

    // Undo can't take the colliders' making back while the zone names them: they stay.
    let colliders_path = folder.join("editor_zone.colliders.ron");
    editor.run(Command::Open(colliders_path.clone())).expect("opens");
    let colliders_blank = Kind::Colliders.blank().expect("blank colliders");
    let mut steps = 0;
    while editor.current().expect("the colliders").text() != colliders_blank {
        editor.run(Command::Undo).expect("undoes");
        steps += 1;
        assert!(steps <= 5, "never got back to the blank");
    }
    let refused = editor.run(Command::Undo).expect_err("the zone names them");
    assert!(refused.contains("editor_zone.zone.ron names editor_zone.colliders.ron"), "{refused}");
    assert!(colliders_path.exists() && folder.join("editor_zone.colliders.ron.meta").exists(), "they stay");

    // Undo, on the probe grid: back to its blank's bytes, its making kept while the zone names it.
    editor.run(Command::Open(grid_path.clone())).expect("opens");
    let grid_blank = Kind::ProbeGrid.blank().expect("a blank grid");
    let mut steps = 0;
    while editor.current().expect("the grid").text() != grid_blank {
        editor.run(Command::Undo).expect("undoes");
        steps += 1;
        assert!(steps <= 5, "never got back to the blank");
    }
    assert_eq!(steps, 2, "its box and its meshes");
    let refused = editor.run(Command::Undo).expect_err("the zone names it");
    assert!(refused.contains("editor_zone.zone.ron names editor_zone.probes.ron"), "{refused}");
    editor.run(Command::Save).expect("saved");

    // Undo, on the zone: back to its blank's bytes, then saved, then gone with its sidecar.
    let zone = scratch.0.join(ZONE_FOLDER).join("editor_zone.zone.ron");
    editor.run(Command::Open(zone.clone())).expect("opens");
    let blank = Kind::Zone.blank().expect("a blank zone");
    let mut steps = 0;
    while editor.current().expect("the zone").text() != blank {
        editor.run(Command::Undo).expect("undoes");
        steps += 1;
        assert!(steps <= 40, "never got back to the blank");
    }
    assert_eq!(steps, 30, "ten fields set and twenty placed");
    editor.run(Command::Save).expect("saved");
    editor.finish_cooks();
    assert_eq!(fs::read_to_string(&zone).expect("the zone"), blank, "the empty zone's bytes");
    let why = editor.run(Command::Undo).expect_err("the scenario names it by path");
    assert!(why.contains("editor-zone.scenario.ron"), "{why}");
    editor.run(Command::Open(scratch.0.join(SCENARIO))).expect("scenario");
    editor.run(Command::SetProperty { path: "zone".into(), value: "None".into() }).expect("unlink");
    editor.run(Command::Save).expect("save the unlink");
    editor.run(Command::Open(zone.clone())).expect("the zone");
    editor.run(Command::Undo).expect("undoes the making");
    assert!(!zone.exists(), "deleted");
    assert!(!scratch.0.join(ZONE_FOLDER).join("editor_zone.zone.ron.meta").exists(), "its sidecar too");
    assert!(scratch.0.join(ZONE_FOLDER).join("editor_zone.colliders.ron").exists(), "the rest stays");

    // With nothing naming it, the grid's making is taken back too.
    editor.run(Command::Open(grid_path.clone())).expect("opens");
    assert_eq!(fs::read_to_string(&grid_path).expect("the grid"), grid_blank, "the empty grid's bytes");
    editor.run(Command::Undo).expect("undoes the making");
    assert!(!grid_path.exists(), "deleted");
    assert!(!folder.join("editor_zone.probes.ron.meta").exists(), "its sidecar too");
}

#[test]
fn undo_creation_checks_both_versions_and_newly_created_dependencies() {
    let scratch = Scratch::new("dependencies");
    let mut editor = editor();
    let folder = scratch.0.join("content/zones/made");
    let zone = folder.join("made.zone.ron");
    let colliders = folder.join("made.colliders.ron");
    editor.run(Command::New { kind: Kind::Zone, path: zone.clone() }).expect("zone");
    editor.run(Command::New { kind: Kind::Colliders, path: colliders.clone() }).expect("colliders");
    let id = editor.current().expect("made").id().to_string();
    editor.run(Command::Open(zone.clone())).expect("zone");
    editor
        .run(Command::SetProperty { path: "colliders".into(), value: format!("Some({id:?})") })
        .expect("link");
    editor.run(Command::Save).expect("save the link");
    editor.run(Command::Undo).expect("unlink");
    editor.run(Command::Open(colliders.clone())).expect("colliders");
    editor.run(Command::Undo).expect_err("the disk still names them");
    assert!(colliders.exists());
    editor.run(Command::SaveAll).expect("save the unlink");
    editor.run(Command::Undo).expect("now unreferenced");
    assert!(!colliders.exists());

    let layer = folder.join("dress.zonelayer.ron");
    editor.run(Command::New { kind: Kind::ZoneLayer, path: layer.clone() }).expect("layer");
    let reference = r#"(type:"sapphire::zone::ZoneDocument",version:2,data:(grid:(cell_size:16.0),layers:["./dress.zonelayer.ron"]))"#;
    fs::write(folder.join("new.zone.ron"), reference).expect("a new dependency");
    editor.run(Command::Undo).expect_err("a zone now names the layer");
    assert!(layer.exists());
}

#[test]
fn undo_creation_finds_escaped_ids_in_pending_and_saved_references() {
    let scratch = Scratch::new("escaped");
    let mut editor = editor();
    let zone = scratch.0.join("content/walk.zone.ron");
    let colliders = scratch.0.join("content/walk.colliders.ron");
    let sidecar = sapphire_document::identity::sidecar_path(&colliders);
    let id = "bd4875b9-430b-47f7-83b3-72e646d71883".parse().expect("an ID");
    editor.run(Command::NewAs { kind: Kind::Colliders, path: colliders.clone(), id }).expect("made");
    let blank =
        r#"(type:"sapphire::zone::ZoneDocument",version:2,data:(grid:(cell_size:16.0),colliders:None))"#;
    fs::write(&zone, blank).expect("zone");
    editor.run(Command::Open(zone.clone())).expect("open");
    let value = r#"Some("\u{62}d4875b9-430b-47f7-83b3-72e646d71883")"#;
    editor.run(Command::SetProperty { path: "colliders".into(), value: value.into() }).expect("link");
    assert!(editor.current().expect("zone").text().contains(value));
    editor.run(Command::Open(colliders.clone())).expect("colliders");
    editor.run(Command::WhereUsed(id)).expect("list");
    assert!(editor.where_used().expect("uses").users.iter().any(|user| user.path == zone && user.names));
    editor.run(Command::Undo).expect_err("the pending zone names them");
    assert!(colliders.exists() && sidecar.exists());

    editor.run(Command::Open(zone.clone())).expect("zone");
    editor.run(Command::Undo).expect("unlink");
    editor.run(Command::Open(colliders.clone())).expect("colliders");
    let external = blank.replace("None", &value.replace(r"\u{62}", r"\x62"));
    assert_eq!(ZoneDocument::from_ron(&external).expect("reads").colliders, Some(id));
    fs::write(&zone, external).expect("saved reference");
    editor.run(Command::Undo).expect_err("the disk still names them");
    assert!(colliders.exists() && sidecar.exists());
    fs::write(zone, blank).expect("remove reference");
    editor.run(Command::Undo).expect("unreferenced");
    assert!(!colliders.exists() && !sidecar.exists());
}

#[test]
fn undo_creation_keeps_both_files_if_the_sidecar_changed() {
    let scratch = Scratch::new("metadata");
    let mut editor = editor();
    let path = scratch.0.join("content/made.colliders.ron");
    editor.run(Command::New { kind: Kind::Colliders, path: path.clone() }).expect("made");
    let sidecar = sapphire_document::identity::sidecar_path(&path);
    let original = fs::read_to_string(&sidecar).expect("sidecar");
    let id = editor.current().expect("made").id().to_string();
    assert!(editor.history_labels().0.expect("undo").contains("Delete made.colliders.ron"));
    for changed in [
        format!("// changed settings\n{original}"),
        original.replace(&id, "092ee6d4-0fe1-49f8-b107-9f453a5cc808"),
    ] {
        fs::write(&sidecar, &changed).expect("external change");
        editor.run(Command::Undo).expect_err("changed");
        assert_eq!(fs::read_to_string(&sidecar).expect("preserved"), changed);
        assert!(path.exists());
    }
    fs::remove_file(&sidecar).expect("gone");
    editor.run(Command::Undo).expect_err("missing");
    assert!(path.exists());
    fs::write(&sidecar, original).expect("restored");
    editor.run(Command::Undo).expect("safe");
    assert!(!path.exists() && !sidecar.exists());
}

#[test]
fn refused_creation_keeps_the_roots_and_shared_new_folders_follow_the_last_undo() {
    for forward in [false, true] {
        let scratch = Scratch::new("folders");
        let mut editor = editor();
        let content = scratch.0.join("content");
        let nested = content.join("new/nested");
        let invalid = Command::New { kind: Kind::Zone, path: nested.join("wrong.suffix") };
        editor.run(invalid).expect_err("bad suffix");
        assert!(editor.documents().roots().is_empty());
        assert!(!content.join("new").exists());
        let mut paths = [nested.join("a.zone.ron"), nested.join("b.zone.ron")];
        for path in &paths {
            editor.run(Command::New { kind: Kind::Zone, path: path.clone() }).expect("new");
        }
        if !forward {
            paths.reverse();
        }
        for path in paths {
            editor.run(Command::Open(path)).expect("open");
            editor.run(Command::Undo).expect("undo");
        }
        assert!(!content.join("new").exists());
        assert!(content.exists(), "preexisting");
    }
}

#[test]
fn save_all_cooks_only_if_a_write_succeeds() {
    let scratch = Scratch::new("save_all");
    let mut editor = editor();
    let first = scratch.0.join("content/first.zone.ron");
    let second = scratch.0.join("content/second.zone.ron");
    for (path, expected) in [(&first, 0), (&second, 1)] {
        editor.run(Command::New { kind: Kind::Zone, path: path.clone() }).expect("new");
        editor
            .run(Command::SetProperty { path: "grid.cell_size".into(), value: "64.0".into() })
            .expect("edit");
        if path == &first {
            fs::write(&first, format!("// external\n{}", Kind::Zone.blank().expect("blank")))
                .expect("change");
        }
        let why = editor.run(Command::SaveAll).expect_err("first in conflict");
        assert!(why.contains(&format!("{expected} saved, 1 failed")), "{why}");
        editor.finish_cooks();
        assert_eq!(editor.cooks_landed(), expected);
    }
}

/// `New` refuses a path a file is at, a name that isn't its kind's and an ID that's taken, each writing nothing;
/// a kind there isn't doesn't read; and what it makes opens clean, with a fresh ID each time.
#[test]
fn new_refuses_what_it_cant_make() {
    let scratch = Scratch::new("refusals");
    let mut editor = editor();
    let zones = scratch.0.join("content/zones/made");
    let zone = zones.join("made.zone.ron");
    editor.run(Command::New { kind: Kind::Zone, path: zone.clone() }).expect("made");
    let current = editor.current().expect("open");
    assert_eq!(current.path(), zone.as_path());
    assert!(!editor.is_dirty(), "a blank opens clean");
    assert_eq!(fs::read_to_string(&zone).expect("written"), Kind::Zone.blank().expect("a blank"));
    let first = current.id();

    let other = zones.join("other.zone.ron");
    editor.run(Command::New { kind: Kind::Zone, path: other.clone() }).expect("made");
    assert_ne!(editor.current().expect("open").id(), first, "a fresh ID");

    let refused = editor.run(Command::New { kind: Kind::Zone, path: zone.clone() }).expect_err("it's there");
    assert!(refused.contains("made.zone.ron"), "{refused}");
    let misnamed = zones.join("made.encounter.ron");
    editor
        .run(Command::New { kind: Kind::Colliders, path: misnamed.clone() })
        .expect_err("not a collider's name");
    assert!(!misnamed.exists());
    let taken = zones.join("taken.colliders.ron");
    editor.run(Command::NewAs { kind: Kind::Colliders, path: taken.clone(), id: first }).expect_err("taken");
    assert!(!taken.exists() && !zones.join("taken.colliders.ron.meta").exists(), "nothing written");
    assert!(Script::parse(r#"(version: 1, commands: [New(kind: Terrain2, path: "a.zone.ron")])"#).is_err());
}

/// `--run`'s word on the cook (`cook_verdict`): a refused cook fails the run, saying what, where and why; one that
/// landed passes, and so does a run with no cook to ask.
#[test]
fn a_refused_cook_fails_the_run() {
    let scratch = Scratch::new("verdict");
    let zone = scratch.0.join("content/zones/made/made.zone.ron");
    let mut refusing = editor();
    refusing.cook_with(Box::new(Refuses));
    refusing.run(Command::New { kind: Kind::Zone, path: zone.clone() }).expect("made");
    refusing.run(Command::Save).expect("saved");
    refusing.finish_cooks();
    let refused = cook_verdict(&refusing).expect_err("refused");
    assert!(refused.contains("the cook refused content/zones/made/made.zone.ron at navigation"), "{refused}");
    assert!(refused.contains("the navmesh holds no spawner"), "{refused}");

    let mut landed = editor();
    landed
        .run(Command::New { kind: Kind::Zone, path: scratch.0.join("content/zones/made/other.zone.ron") })
        .expect("made");
    landed.run(Command::Save).expect("saved");
    landed.finish_cooks();
    assert!(
        landed.cook_stats().is_some_and(|stats| stats.cooks > 0 && stats.cooks_failed == 0),
        "a cook landed"
    );
    assert_eq!(cook_verdict(&landed), Ok(()));

    // No `--content`, as a walk of T20's runs: no cook to ask, and nothing refused.
    let mut uncooked =
        Editor::new(Options { link: Some("127.0.0.1:9".parse().expect("an address")), ..Options::default() });
    uncooked.documents_mut().set_roots(Vec::new());
    uncooked
        .run(Command::New { kind: Kind::Zone, path: scratch.0.join("content/zones/made/third.zone.ron") })
        .expect("made");
    uncooked.run(Command::Save).expect("saved");
    uncooked.finish_cooks();
    assert_eq!(uncooked.cook_stats().map(|stats| stats.cooks), None, "no cook");
    assert_eq!(cook_verdict(&uncooked), Ok(()), "no cook asked");
}

/// A session records a `New` as `NewAs` with the ID it drew, so playing the recording makes the same sidecar.
#[test]
fn a_session_records_new_with_its_id() {
    let scratch = Scratch::new("recorded");
    let mut editor = editor();
    editor.record_to(scratch.0.join("session.commands.ron"));
    let path = scratch.0.join("content/zones/made/made.colliders.ron");
    editor.run(Command::New { kind: Kind::Colliders, path: path.clone() }).expect("made");
    let id = editor.current().expect("open").id();
    let recorded = editor.recorded().expect("recording").commands.clone();
    assert!(
        recorded.iter().any(|command| matches!(command, Command::NewAs { kind: Kind::Colliders, id: drawn, .. } if *drawn == id)),
        "{recorded:?}"
    );
}

fn check_child(replay: Replay) -> Result<(), String> {
    let expected = Replay::decode(RECORDING).unwrap();
    if replay.scenario() != "editor-zone" || replay.ticks() != expected.ticks() {
        return Err(format!(
            "expected editor-zone for {} ticks, got {} for {}",
            expected.ticks(),
            replay.scenario(),
            replay.ticks()
        ));
    }
    if replay.actions().ne(expected.actions()) {
        return Err("the child's inputs differ from into-the-yard".to_owned());
    }
    let mut player = Player::new(replay, &SCENARIOS).map_err(|error| error.to_string())?;
    let mut entered = false;
    while player.step() {
        entered |= player.simulation().zone().is_some_and(|zone| zone.stats().encounters_started > 0);
    }
    if !entered {
        return Err("the child never reached the yard encounter".to_owned());
    }
    let played = player.finish();
    let file = repository().join("tests/replays").join(checksums_file_name(ARCHITECTURE));
    let committed =
        ChecksumFile::parse(&fs::read_to_string(&file).expect("the committed checksums")).expect("reads");
    let recorded = committed.get("editor-zone").expect("the committed editor-zone replay's checksums");
    if played.trail.ticks() != recorded.ticks() {
        return Err("the child did not complete the entire checksum trail".to_owned());
    }
    if let Some(difference) = recorded.first_difference(&played.trail) {
        return Err(format!("the child's replay diverged: {difference:?}"));
    }
    Ok(())
}

#[test]
fn only_the_complete_script_reaching_the_encounter_and_all_checksums_passes() {
    let original = Replay::decode(RECORDING).unwrap();
    let changed = |name, ticks, alter| {
        let mut clip = Recorder::new(name, original.config(), original.tables_hash()).unwrap();
        for (tick, action) in original.actions().take(ticks).enumerate() {
            let action = if alter && tick == 2399 { original.actions().next().unwrap() } else { action };
            clip.push(&action).unwrap();
        }
        clip.finish()
    };
    for ticks in [0, 1, 56, 122, 2399] {
        assert!(check_child(changed("editor-zone", ticks, false)).is_err());
    }
    assert!(check_child(changed("duel", 2400, false)).is_err());
    assert!(check_child(changed("editor-zone", 2400, true)).is_err());
    check_child(original).unwrap();
}

/// The recording the real sandbox kept in Exit test 9 must reach the encounter and every checksum.
#[test]
#[ignore = "reads the recording the script's real run keeps: docs/m6-exit-run.md, Exit test 9"]
fn the_kept_recording_reaches_the_committed_checksums() {
    let kept = repository().join(KEPT);
    let bytes =
        fs::read(&kept).unwrap_or_else(|error| panic!("{}: {error}; run the script first", kept.display()));
    let replay = Replay::decode(&bytes).expect("a replay");
    let ticks = replay.ticks();
    check_child(replay).unwrap();
    eprintln!("the kept recording reaches the committed checksums over its {ticks} ticks");
}
