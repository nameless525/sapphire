//! Editor scripts in Luau (M6 T20), run by the binary's `--run` as a script of commands is (`tests/scripts.rs`),
//! and in the process where a test must look at the history after: a rename of a spawner across a zone and its
//! encounters as one step of undo, a step that raises leaving everything as it was, and a check that reads and
//! raises. Each runs on a copy of the Lantern Ward's zone and encounters in a folder of its own, every copy with
//! an ID of its own (a copy that kept the shipped ID would be no document to edit), and the zone listing the
//! copies. The court's copy names the boss's spawner too, so two encounters name it, and a copy of the town's
//! zone has an exit that arrives at it.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command as Process, Output};
use std::sync::atomic::{AtomicU32, Ordering};

use sapphire_document::identity;
use sapphire_editor::commands::Command;
use sapphire_editor::{Editor, Options};
use sapphire_zone::{EncounterDocument, ZoneDocument};

const ZONE: &str = include_str!("../../../content/zones/lantern_ward/lantern_ward.zone.ron");
const ENCOUNTERS: [(&str, &str); 4] = [
    ("market", include_str!("../../../content/zones/lantern_ward/market.encounter.ron")),
    ("garden", include_str!("../../../content/zones/lantern_ward/garden.encounter.ron")),
    ("court", include_str!("../../../content/zones/lantern_ward/court.encounter.ron")),
    ("terrace", include_str!("../../../content/zones/lantern_ward/terrace.encounter.ron")),
];
const TOWN: &str = include_str!("../../../content/zones/town/town.zone.ron");
/// The town's one exit, which the copy turns toward the ward's copy and its boss's spawner.
const TOWN_EXIT: &str = r#"to: "5f3ac6de-0b7c-4f21-9d3e-7a1e64c2b805", arrive: "player_start""#;
const RENAME: &str = include_str!("luau/rename_spawner.edit.luau");
const CHECK: &str = include_str!("luau/check_spawners.edit.luau");

/// The spawner the rename script renames, and what to.
const FROM: &str = "\"boss\"";
const TO: &str = "\"court_dais\"";

/// A copy of the ward in a folder of its own, gone when it ends.
struct Ward {
    dir: PathBuf,
    zone: PathBuf,
    /// Each encounter's copy, in [`ENCOUNTERS`]' order.
    encounters: Vec<PathBuf>,
    /// The town's copy, whose one exit arrives at the ward's boss's spawner.
    town: PathBuf,
}

impl Ward {
    fn new(name: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("sapphire_editor_luau_{name}_{}_{unique}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("a temp dir");
        let mut zone_text = ZONE.to_owned();
        let mut encounters = Vec::new();
        for (name, text) in ENCOUNTERS {
            let shipped = ZONE_ENCOUNTER_IDS[encounters.len()];
            let id = identity::new_id().expect("an ID");
            zone_text = zone_text.replace(shipped, &id.to_string());
            // The court's last wave names the boss's spawner as well as the terrace's one wave does.
            let text = if name == "court" {
                text.replace(
                    r#""court_spawn_c", "court_spawn_d"]"#,
                    r#""court_spawn_c", "court_spawn_d", "boss"]"#,
                )
            } else {
                text.to_owned()
            };
            encounters.push(write_with_id(
                &dir.join(format!("{name}.encounter.ron")),
                &text,
                id,
                "Encounter(())",
            ));
        }
        assert!(
            !ZONE_ENCOUNTER_IDS.iter().any(|id| zone_text.contains(id)),
            "the zone lists only the copies"
        );
        let zone_id = identity::new_id().expect("an ID");
        let zone = write_with_id(&dir.join("lantern_ward.zone.ron"), &zone_text, zone_id, "Zone(())");
        assert_eq!(TOWN.matches(TOWN_EXIT).count(), 1, "the town has its one exit");
        let town_text = TOWN.replace(TOWN_EXIT, &format!(r#"to: "{zone_id}", arrive: "boss""#));
        let town = write_with_id(
            &dir.join("town.zone.ron"),
            &town_text,
            identity::new_id().expect("an ID"),
            "Zone(())",
        );
        Self { dir, zone, encounters, town }
    }

    /// Every file's path and bytes: the ward's zone, its encounters, the town.
    fn files(&self) -> Vec<(PathBuf, String)> {
        std::iter::once(&self.zone)
            .chain(&self.encounters)
            .chain([&self.town])
            .map(|path| (path.clone(), read(path)))
            .collect()
    }

    fn script(&self, name: &str, text: &str) -> PathBuf {
        let path = self.dir.join(name);
        fs::write(&path, text).expect("a script");
        path
    }

    /// The editor binary, on the zone, running `script` from the ward's folder.
    fn run(&self, script: &str) -> Output {
        Process::new(env!("CARGO_BIN_EXE_sapphire_editor"))
            .arg(&self.zone)
            .args(["--run", script, "--link", "127.0.0.1:9", "--content"])
            .arg(self.dir.join("no cook here"))
            .current_dir(&self.dir)
            .output()
            .expect("it runs")
    }

    /// An editor in this process, on the zone, as `--run` starts one.
    fn editor(&self) -> Editor {
        Editor::new(Options {
            file: Some(self.zone.clone()),
            content: Some(self.dir.join("no cook here")),
            link: Some("127.0.0.1:9".parse().expect("an address")),
            pipeline: None,
            game: None,
        })
    }
}

impl Drop for Ward {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// The IDs the shipped zone lists its encounters by, in [`ENCOUNTERS`]' order.
const ZONE_ENCOUNTER_IDS: [&str; 4] = [
    "9c124ff2-ab3d-4b6c-a281-79dc6eade2ec",
    "f2a2a203-7ac5-4a8b-91ec-4366daa62246",
    "3e7d6965-beed-4aee-86c8-ea292239a816",
    "a03f7333-c342-4c3b-bbc4-dd3a096e9297",
];

fn write_with_id(path: &Path, text: &str, id: sapphire_assets::AssetId, importer: &str) -> PathBuf {
    fs::write(path, text).expect("a copy");
    fs::write(identity::sidecar_path(path), identity::sidecar_text(id, Some(importer))).expect("its sidecar");
    path.to_owned()
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

#[track_caller]
fn assert_ran(output: &Output) {
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
}

/// What the cook holds a zone and the encounters it lists to: each reads and cooks, and each names only what the
/// zone has (the pipeline's `check_encounter_in`, by the same calls).
fn cooks(ward: &Ward) -> Result<(), String> {
    let zone = ZoneDocument::from_ron(&read(&ward.zone)).map_err(|error| error.to_string())?;
    zone.check().map_err(|error| error.to_string())?;
    let simulation = zone.simulation().map_err(|error| error.to_string())?;
    for path in &ward.encounters {
        let encounter = EncounterDocument::from_ron(&read(path)).map_err(|error| error.to_string())?;
        encounter.cook().map_err(|error| format!("{}: {error}", path.display()))?;
        encounter.check_in(&simulation).map_err(|error| format!("{}: {error}", path.display()))?;
    }
    Ok(())
}

/// Every file as a hand edit of the rename leaves it: the boss's spawner called by its new name wherever it was
/// called by its old, and nothing else moved.
fn renamed(before: &[(PathBuf, String)]) -> Vec<(PathBuf, String)> {
    before.iter().map(|(path, text)| (path.clone(), text.replace(FROM, TO))).collect()
}

/// The script renames the spawner in the zone, in both encounters that name it and in the town's exit that
/// arrives at it, and saves: each file is what a hand edit makes of it, the two encounters that don't name it are
/// untouched, and the cook's checks of the copy refuse nothing.
#[test]
fn a_script_renames_a_spawner_and_every_encounter_naming_it() {
    let ward = Ward::new("rename");
    let before = ward.files();
    assert!(cooks(&ward).is_ok(), "the copy cooks before");
    ward.script("rename_spawner.edit.luau", RENAME);
    assert_ran(&ward.run("rename_spawner.edit.luau"));
    let after = ward.files();
    assert_eq!(after, renamed(&before));
    let changed: Vec<&Path> = before
        .iter()
        .zip(&after)
        .filter(|(was, now)| was.1 != now.1)
        .map(|(was, _)| was.0.as_path())
        .collect();
    let (court, terrace) = (ward.encounters[2].as_path(), ward.encounters[3].as_path());
    assert_eq!(
        changed,
        [ward.zone.as_path(), court, terrace, ward.town.as_path()],
        "the zone, the court, the terrace and the town"
    );
    assert!(read(&ward.town).contains(r#"arrive: "court_dais""#), "the town's exit arrives at the new name");
    cooks(&ward).unwrap_or_else(|why| panic!("the renamed copy is refused: {why}"));
}

/// The rename is one step of undo across the four documents it edits: one undo gives back every file's bytes,
/// and one redo the renamed bytes.
#[test]
fn one_undo_takes_the_rename_back_from_every_file_and_one_redo_does_it_again() {
    let ward = Ward::new("undo");
    let before = ward.files();
    let script = ward.script("rename_spawner.edit.luau", RENAME);
    let mut editor = ward.editor();
    editor.run_luau(&script).unwrap_or_else(|why| panic!("{why}"));
    let after = renamed(&before);
    assert_eq!(ward.files(), after, "saved");

    editor.run(Command::Undo).unwrap_or_else(|why| panic!("{why}"));
    editor.run(Command::SaveAll).unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(ward.files(), before, "one undo, every file");
    editor.run(Command::Undo).unwrap_or_else(|why| panic!("{why}"));
    editor.run(Command::SaveAll).unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(ward.files(), before, "nothing older to take back");

    editor.run(Command::Redo).unwrap_or_else(|why| panic!("{why}"));
    editor.run(Command::SaveAll).unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(ward.files(), after, "one redo, every file");
}

/// A script whose step raises after editing the zone and an encounter: the step is taken back, so a save after
/// it, the error caught, writes every file as it was, and nothing is left unsaved. Uncaught, the run fails at the
/// script's line, naming the error, and writes nothing.
#[test]
fn a_script_that_raises_half_way_through_its_step_leaves_every_file_as_it_was() {
    let step = r#"
local zone = editor.documents("Zone")[1].path
local court = string.gsub(zone, "lantern_ward%.zone%.ron$", "court.encounter.ron")
editor.run(string.format("Open(%q)", zone))
local ok, why = pcall(editor.step, "rename half way", function()
    editor.run('SetProperty(path: "spawners[\\"boss\\"].name", value: "\\"court_dais\\"")')
    editor.run(string.format("Open(%q)", court))
    editor.run('SetProperty(path: "waves[1].spawners[2]", value: "\\"court_dais\\"")')
    assert(editor.get(court, "waves[1].spawners[2]") == "court_dais", "the step's edits are there to read")
    error("half way")
end)
assert(not ok and string.find(why, "half way"), why)
assert(editor.get(zone, 'spawners["boss"].name') == "boss", "taken back")
editor.run("SaveAll")
"#;
    let ward = Ward::new("halfway");
    let before = ward.files();
    let script = ward.script("half_way.edit.luau", step);
    let mut editor = ward.editor();
    editor.run_luau(&script).unwrap_or_else(|why| panic!("{why}"));
    assert_eq!(ward.files(), before);
    assert!(editor.documents().dirty().is_empty(), "nothing unsaved");
    drop(editor);

    ward.script("uncaught.edit.luau", &step.replace("local ok, why = pcall(editor.step, ", "editor.step("));
    let output = ward.run("uncaught.edit.luau");
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("uncaught.edit.luau:10: half way"), "{error}");
    assert_eq!(ward.files(), before);
}

/// A step can't hold a command that would end it half way, a save or an undo: the script fails there, and the
/// step is taken back.
#[test]
fn a_step_refuses_a_command_that_would_end_it() {
    let ward = Ward::new("ends");
    let before = ward.files();
    let script = ward.script(
        "save_in_step.edit.luau",
        r#"
editor.run(string.format("Open(%q)", editor.documents("Zone")[1].path))
editor.step("rename and save", function()
    editor.run('SetProperty(path: "spawners[\\"boss\\"].name", value: "\\"court_dais\\"")')
    editor.run("SaveAll")
end)
"#,
    );
    let mut editor = ward.editor();
    let error = editor.run_luau(&script).expect_err("refused");
    assert!(
        error.contains("save_in_step.edit.luau:5: `SaveAll`: SaveAll would end the step under way"),
        "{error}"
    );
    assert!(editor.documents().dirty().is_empty(), "taken back");
    assert_eq!(ward.files(), before);
}

/// Passes of the interface let go of the step's gesture, as they do of a drag whose button came up unseen: they're
/// refused in a step, which is taken back, so a save after the error, caught, writes every file as it was.
#[test]
fn a_step_refuses_passes_and_takes_back_what_it_edited_before_them() {
    let ward = Ward::new("idle");
    let before = ward.files();
    let script = ward.script(
        "idle_in_step.edit.luau",
        r#"
editor.run(string.format("Open(%q)", editor.documents("Zone")[1].path))
local ok, why = pcall(editor.step, "rename and draw", function()
    editor.run('SetProperty(path: "spawners[\\"boss\\"].name", value: "\\"court_dais\\"")')
    editor.run("Idle(passes: 2, width: 800, height: 600)")
end)
assert(not ok, "refused")
editor.run("SaveAll")
"#,
    );
    let mut editor = ward.editor();
    editor.run_luau(&script).unwrap_or_else(|why| panic!("{why}"));
    assert!(editor.documents().dirty().is_empty(), "taken back");
    assert_eq!(ward.files(), before);
}

/// A grab would end the step's gesture and begin its own, and a script could never let go of it, so a script's
/// grab is refused: inside a step, the step is taken back, the edit before it too, and a save after the error,
/// caught, writes every file as it was.
#[test]
fn a_step_refuses_a_grab_and_takes_back_what_it_edited_before_it() {
    let ward = Ward::new("grab");
    let before = ward.files();
    let script = ward.script(
        "grab_in_step.edit.luau",
        r#"
editor.run(string.format("Open(%q)", editor.documents("Zone")[1].path))
local ok, why = pcall(editor.step, "rename and grab", function()
    editor.run('SetProperty(path: "spawners[\\"boss\\"].name", value: "\\"court_dais\\"")')
    editor.run("Grab(handle: Move(X), from: (0.0, 10.0, 0.0), toward: (0.0, -1.0, 0.0))")
    editor.run('SetProperty(path: "spawners[\\"player_start\\"].name", value: "\\"start\\"")')
    error("not reached")
end)
assert(not ok and string.find(why, "grab_in_step.edit.luau:5: `Grab", 1, true), why)
assert(string.find(why, "is a pointer's", 1, true), why)
editor.run("SaveAll")
"#,
    );
    let mut editor = ward.editor();
    editor.run_luau(&script).unwrap_or_else(|why| panic!("{why}"));
    assert!(editor.documents().dirty().is_empty(), "taken back");
    assert_eq!(ward.files(), before);
}

/// The check script reads and raises: on a copy whose garden names a spawner the zone hasn't, it fails naming the
/// garden's file and the path in it; on the copy as shipped, it passes.
#[test]
fn a_check_script_names_the_file_and_path_of_a_spawner_its_zone_hasnt() {
    let ward = Ward::new("check");
    ward.script("check_spawners.edit.luau", CHECK);
    assert_ran(&ward.run("check_spawners.edit.luau"));

    let garden = &ward.encounters[1];
    fs::write(garden, read(garden).replace("\"garden_spawn_c\"", "\"garden_spawn_z\"")).expect("an edit");
    let output = ward.run("check_spawners.edit.luau");
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    let expected = format!(
        "{}: `waves[0].spawners[1]`: the zone {} has no spawner `garden_spawn_z`",
        garden.display(),
        ward.zone.display()
    );
    assert!(error.contains(&expected), "{error}");
}

/// The check passes on the shipped content, run from the repository's root with no document named, as its head
/// says. It reads every zone and encounter under `content/` and writes nothing.
#[test]
fn the_check_script_passes_on_the_shipped_content() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).expect("the workspace");
    let cook = std::env::temp_dir().join(format!("sapphire_editor_luau_no_cook_{}", std::process::id()));
    let output = Process::new(env!("CARGO_BIN_EXE_sapphire_editor"))
        .args(["--run", "tools/sapphire_editor/tests/luau/check_spawners.edit.luau", "--link", "127.0.0.1:9"])
        .arg("--content")
        .arg(&cook)
        .current_dir(root)
        .output()
        .expect("it runs");
    assert_ran(&output);
}
