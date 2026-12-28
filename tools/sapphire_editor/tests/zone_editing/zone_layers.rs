//! A zone's layers in the editor (M6 T8b), driven as a script drives them and, for the pane's toggle and its "Move
//! to" menu, as a hand does, with no window and no GPU: a zone opens with its layers and saves to their bytes; a
//! hidden layer's objects are neither marked nor picked; a move to a layer keeps an entry's ID and its colliders'
//! names, as one step of both documents that one undo takes back to both files' bytes; an entry added or copied in
//! a layer takes an ID none of the zone's documents has, and a drag of a layer's placement lands in the layer and
//! takes the zone's colliders with it.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use egui::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{By, Queryable};
use sapphire_assets::AssetId;
use sapphire_colliders::ColliderDocument;
use sapphire_editor::commands::{Command, SCRIPT_SUFFIX, Script};
use sapphire_editor::gizmo::ViewCamera;
use sapphire_editor::{Editor, Options};
use sapphire_math::Vec3;
use sapphire_render::CameraData;
use sapphire_zone::{ZoneDocument, ZoneLayer};

const ZONE: &str = r#"// A zone of the layers' tests: a post of its own, and two layers.
(
    type: "sapphire::zone::ZoneDocument",
    version: 2,
    data: (
        grid: (cell_size: 16.0),
        placements: [
            (id: "post", prefab: "2c0ce8b4-10c6-4cdd-b546-4249a9601188", at: (0.0, 3.0, 0.0), colliders: ["post"]),
        ],
        lights: [(id: "lamp", position: (0.0, 2.0, 6.0), color: (1.0, 1.0, 1.0), intensity: 4.0, range: 3.0)],
        colliders: Some("6a1f2e3d-4c5b-4a69-8778-9f0e1d2c3b4a"),
        spawners: [(name: "player_start", position: (12.0, 0.0, 0.0), spawns: "player")],
        layers: ["dressing.zonelayer.ron", "lights/night.zonelayer.ron"],
    ),
)
"#;

/// The first layer: a gate and a crate, far from the post.
const DRESSING: &str = r#"// The square's dressing.
(
    type: "sapphire::zone::ZoneLayer",
    version: 1,
    data: (
        placements: [
            (id: "gate", prefab: "2c0ce8b4-10c6-4cdd-b546-4249a9601188", at: (6.0, 0.0, 0.0), colliders: ["gate"]),
        ],
        instances: [(id: "crate", mesh: "f6dcae8b-5937-4299-ba5e-e2f026fc2762", at: (-6.0, 0.0, 6.0))],
    ),
)
"#;

/// The second layer: a light alone.
const NIGHT: &str = r#"(
    type: "sapphire::zone::ZoneLayer",
    version: 1,
    data: (
        lights: [(id: "beam", position: (6.0, 4.0, 12.0), color: (1.0, 1.0, 1.0), intensity: 4.0, range: 5.0)],
    ),
)
"#;

const COLLIDERS: &str = r#"(
    type: "sapphire::colliders::ColliderDocument",
    version: 1,
    data: (
        colliders: [
            (name: "post", shape: Box(half_extents: (0.5, 2.0, 0.5)), position: (0.0, 5.0, 0.0)),
            (name: "gate", shape: Box(half_extents: (1.0, 1.0, 0.25)), position: (8.0, 1.0, 0.0)),
        ],
    ),
)
"#;

const COLLIDERS_META: &str = r#"(
    type: "sapphire::assets::AssetMeta",
    version: 1,
    data: (
        id: "6a1f2e3d-4c5b-4a69-8778-9f0e1d2c3b4a",
        importer: Colliders(()),
    ),
)
"#;

/// Where every ray of these tests starts: above and aside of all of it.
const EYE: Vec3 = Vec3::new(3.0, 25.0, -10.0);

/// A directory of this test's own, gone when it ends.
struct TestDir(PathBuf);

impl TestDir {
    fn new(name: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir()
            .join(format!("sapphire_editor_layers_{name}_{}_{unique}", std::process::id()));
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
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The zone, its layers and its colliders in a folder of their own.
struct Files {
    dir: TestDir,
    zone: PathBuf,
    dressing: PathBuf,
    night: PathBuf,
    colliders: PathBuf,
}

impl Files {
    fn new(name: &str) -> Self {
        let dir = TestDir::new(name);
        let zone = dir.write("z/square.zone.ron", ZONE);
        let dressing = dir.write("z/dressing.zonelayer.ron", DRESSING);
        let night = dir.write("z/lights/night.zonelayer.ron", NIGHT);
        let colliders = dir.write("z/square.colliders.ron", COLLIDERS);
        dir.write("z/square.colliders.ron.meta", COLLIDERS_META);
        Self { dir, zone, dressing, night, colliders }
    }

    fn options(&self) -> Options {
        Options {
            file: Some(self.zone.clone()),
            content: Some(self.dir.0.join("no cook here")),
            link: Some("127.0.0.1:9".parse().expect("an address")),
            pipeline: None,
            game: None,
        }
    }

    /// An editor on the zone, as `--run` starts one.
    fn editor(&self) -> Editor {
        Editor::new(self.options())
    }

    /// An editor on the zone in a harness, as a person has one.
    fn harness(&self) -> Harness<'static, Editor> {
        let options = self.options();
        Harness::builder()
            .with_size((1400.0, 900.0))
            .with_accessibility_check(false)
            .with_step_dt(0.5)
            .build_ui_state(|ui, editor: &mut Editor| editor.ui(ui), Editor::new(options))
    }

    /// Runs `commands` on `editor` from a script in the folder, as `--run` does.
    #[track_caller]
    fn run(&self, editor: &mut Editor, commands: &str) {
        let path = self.dir.0.join(format!("twin{SCRIPT_SUFFIX}"));
        fs::write(&path, format!("(version: 1, commands: [{commands}])")).expect("a script");
        let script = Script::read(&path).unwrap_or_else(|error| panic!("{error}"));
        if let Err(error) = editor.run_script(&script) {
            panic!("{error}");
        }
    }

    /// What's on disk of each of the zone's files: the zone, its layers and its colliders.
    fn disk(&self) -> [String; 4] {
        [&self.zone, &self.dressing, &self.night, &self.colliders]
            .map(|path| fs::read_to_string(path).expect("a file"))
    }

    fn layer(&self, path: &Path) -> ZoneLayer {
        ZoneLayer::from_ron(&fs::read_to_string(path).expect("a layer")).expect("it reads")
    }

    fn zone(&self) -> ZoneDocument {
        ZoneDocument::from_ron(&fs::read_to_string(&self.zone).expect("the zone")).expect("it reads")
    }

    fn colliders(&self) -> ColliderDocument {
        ColliderDocument::from_ron(&fs::read_to_string(&self.colliders).expect("saved")).expect("reads")
    }

    /// The ID the editor knows a file by: its sidecar's.
    fn id_of(&self, path: &Path) -> AssetId {
        let mut sidecar = path.as_os_str().to_owned();
        sidecar.push(".meta");
        let text = fs::read_to_string(sidecar).expect("opening it wrote its sidecar");
        let id = text.split("id: \"").nth(1).and_then(|rest| rest.split('"').next()).expect("an ID");
        id.parse().expect("an asset ID")
    }
}

/// The ray from the eye through `point`, as a command spells it.
fn ray_through(point: Vec3) -> String {
    let [x, y, z] = EYE.to_array();
    let [dx, dy, dz] = (point - EYE).normalize().to_array();
    format!("from: ({x:?}, {y:?}, {z:?}), toward: ({dx:?}, {dy:?}, {dz:?})")
}

/// A pick through `point`, as a click on it does.
fn pick_at(point: Vec3) -> String {
    format!("PickInZone({}, reach: 0.01, adding: false)", ray_through(point))
}

/// What's selected, by its document and keyed path.
fn selected(editor: &Editor) -> Vec<(AssetId, String)> {
    editor.selection().iter().map(|object| (object.document, object.path.to_string())).collect()
}

/// The zone opens with both its layers, lists their objects after its own and draws them all; saved, every file
/// is its bytes.
#[test]
fn a_zone_opens_with_its_layers_and_saves_to_their_bytes() {
    let files = Files::new("open");
    let mut editor = files.editor();
    let objects = editor.zone_objects().expect("a zone");
    let keys: Vec<&str> = objects.objects.iter().map(|object| object.key.as_str()).collect();
    assert_eq!(
        keys,
        ["post", "gate", "crate", "lamp", "beam", "player_start"],
        "by kind, the zone's own first"
    );
    // The zone's heading, its three kinds and their objects (7); the dressing's heading, its two kinds and their
    // objects (5); the night's heading, its kind and its light (3).
    assert_eq!(editor.zone_rows(), Some(7 + 5 + 3));
    // Each file written after an edit, then again after its undo: the bytes they started as.
    files.run(
        &mut editor,
        &format!(
            r#"SelectObjects([(document: "z/dressing.zonelayer.ron", path: "placements[\"gate\"]")]),
               Grab(handle: Move(X), {}), DragTo({}), End, SaveAll"#,
            ray_through(Vec3::new(6.5, 0.0, 0.0)),
            ray_through(Vec3::new(8.5, 0.0, 0.0))
        ),
    );
    assert_ne!(files.disk()[1], DRESSING, "the drag was written");
    files.run(&mut editor, "Undo, SaveAll");
    assert_eq!(
        files.disk(),
        [ZONE, DRESSING, NIGHT, COLLIDERS].map(str::to_owned),
        "and undone, to its bytes"
    );
    // Each opened as a document of its own, with a sidecar the cook doesn't read.
    let (dressing, night) = (files.id_of(&files.dressing), files.id_of(&files.night));
    assert_ne!(dressing, night);
    files.run(&mut editor, &pick_at(Vec3::new(6.0, 4.0, 12.0)));
    assert_eq!(selected(&editor), [(night, r#"lights["beam"]"#.to_owned())], "a pick selects in the layer");
}

/// A hidden layer's objects are neither marked nor picked, and shown again they are: by the script's command and
/// by the toggle on the layer's heading, which runs it.
#[test]
fn a_hidden_layer_is_neither_marked_nor_picked() {
    let files = Files::new("hidden");
    let mut editor = files.editor();
    let gate = Vec3::new(6.0, 0.0, 0.0);
    let dressing = files.id_of(&files.dressing);
    files.run(&mut editor, &pick_at(gate));
    assert_eq!(selected(&editor), [(dressing, r#"placements["gate"]"#.to_owned())]);
    files.run(&mut editor, r#"ShowLayer(layer: "dressing.zonelayer.ron", shown: false)"#);
    let marked = editor.zone_objects().expect("a zone");
    assert!(marked.objects.iter().all(|object| object.key != "gate" && object.key != "crate"), "not marked");
    assert_eq!(marked.objects.len(), 4);
    files.run(&mut editor, &pick_at(gate));
    assert!(editor.selection().is_empty(), "nor picked: {:?}", selected(&editor));
    files.run(&mut editor, r#"ShowLayer(layer: "dressing.zonelayer.ron", shown: true)"#);
    files.run(&mut editor, &pick_at(gate));
    assert_eq!(selected(&editor), [(dressing, r#"placements["gate"]"#.to_owned())], "shown again");
    let refused = editor.run(
        Command::parse(r#"ShowLayer(layer: "elsewhere.zonelayer.ron", shown: false)"#).expect("a command"),
    );
    assert!(refused.is_err(), "a layer the zone doesn't name: {refused:?}");

    // The hand's twin: the layer's heading is its toggle.
    let mut harness = files.harness();
    harness.run_steps(2);
    harness.get(By::new().label_contains("dressing.zonelayer.ron  2")).click();
    harness.run_steps(2);
    let marked = harness.state_mut().zone_objects().expect("a zone");
    assert_eq!(marked.objects.len(), 4, "the toggle hid it");
    harness.get(By::new().label_contains("dressing.zonelayer.ron  2")).click();
    harness.run_steps(2);
    assert_eq!(harness.state_mut().zone_objects().expect("a zone").objects.len(), 6, "and showed it");
    assert_eq!(files.disk(), [ZONE, DRESSING, NIGHT, COLLIDERS].map(str::to_owned), "the cook doesn't care");
}

/// A move of the post to the dressing keeps its ID and its collider's name, the selection following it, as one step
/// of both documents: one undo puts both files back to their bytes. A drag of it then lands in the layer and takes
/// its collider with it. The pane's "Move to" menu does what the script does.
#[test]
fn a_move_to_a_layer_is_one_step_of_both_documents() {
    let files = Files::new("move");
    let mut editor = files.editor();
    let dressing = files.id_of(&files.dressing);
    files.run(
        &mut editor,
        r#"SelectObjects([(document: "z/square.zone.ron", path: "placements[\"post\"]")])"#,
    );
    files.run(&mut editor, r#"MoveToLayer(Some("dressing.zonelayer.ron")), SaveAll"#);
    assert!(files.zone().placements.is_empty(), "out of the zone's own");
    let layer = files.layer(&files.dressing);
    let ids: Vec<&str> = layer.placements.iter().map(|placement| placement.id.as_str()).collect();
    assert_eq!(ids, ["gate", "post"], "at the end of the layer's");
    assert_eq!(layer.placements[1].colliders, ["post"], "its colliders' names kept");
    assert_eq!(files.disk()[3], COLLIDERS, "and the colliders as they were");
    assert_eq!(
        selected(&editor),
        [(dressing, r#"placements["post"]"#.to_owned())],
        "the selection follows it"
    );
    files.run(&mut editor, "Undo, SaveAll");
    assert_eq!(files.disk(), [ZONE, DRESSING, NIGHT, COLLIDERS].map(str::to_owned), "one undo is both files");
    files.run(&mut editor, "Redo");
    files.run(
        &mut editor,
        r#"SelectObjects([(document: "z/dressing.zonelayer.ron", path: "placements[\"post\"]")])"#,
    );
    files.run(
        &mut editor,
        &format!(
            "Grab(handle: Move(X), {}), DragTo({}), End, SaveAll",
            ray_through(Vec3::new(0.5, 3.0, 0.0)),
            ray_through(Vec3::new(2.5, 3.0, 0.0))
        ),
    );
    let post = files.layer(&files.dressing).placements[1].clone();
    assert_eq!(post.at, [2.0, 3.0, 0.0], "the drag lands in the layer");
    let colliders = files.colliders();
    let collider = colliders.colliders.iter().find(|entry| entry.name == "post").expect("the post's");
    assert_eq!(collider.position, [2.0, 5.0, 0.0], "and takes the zone's collider with it");
    // The zone is still the current document, and an undo from it takes back the layer's drag, its collider too.
    files.run(&mut editor, "Undo, SaveAll");
    assert_eq!(files.layer(&files.dressing).placements[1].at, [0.0, 3.0, 0.0], "the drag taken back");
    assert_eq!(files.disk()[3], COLLIDERS, "with its collider");
    let refused =
        editor.run(Command::parse(r#"MoveToLayer(Some("elsewhere.zonelayer.ron"))"#).expect("a command"));
    assert!(refused.is_err(), "{refused:?}");
    files.run(
        &mut editor,
        r#"SelectObjects([(document: "z/square.zone.ron", path: "spawners[\"player_start\"]")])"#,
    );
    let refused =
        editor.run(Command::parse(r#"MoveToLayer(Some("dressing.zonelayer.ron"))"#).expect("a command"));
    assert!(refused.is_err_and(|why| why.contains("a layer holds")), "a layer has no spawners");

    // The hand's twin, back to the zone's own: the bar's menu.
    let files = Files::new("move_by_hand");
    let mut harness = files.harness();
    harness.run_steps(2);
    // The post's row selects it.
    harness.get(By::new().label_contains("(0.00, 3.00, 0.00)")).click();
    harness.run_steps(2);
    assert_eq!(harness.state().selection().len(), 1, "the row selected the post");
    harness.get(By::new().label("Move to")).click();
    harness.run_steps(2);
    // The menu's own button, drawn over the pane.
    let buttons: Vec<_> =
        harness.query_all(By::new().role(Role::Button).label("dressing.zonelayer.ron")).collect();
    buttons.last().expect("the menu's button").click();
    harness.run_steps(2);
    let script = Script::parse("(version: 1, commands: [SaveAll])").expect("a script");
    harness.state_mut().run_script(&script).expect("it runs");
    let ids: Vec<String> =
        files.layer(&files.dressing).placements.iter().map(|placement| placement.id.clone()).collect();
    assert_eq!(ids, ["gate", "post"], "the menu moved it as the script did");
}

/// An entry added in a layer, or copied there, takes an ID none of the zone's documents has: one the zone has is
/// refused, as one another layer has is.
#[test]
fn an_entry_added_in_a_layer_keeps_ids_unique_across_the_zone() {
    let files = Files::new("add");
    let mut editor = files.editor();
    files.run(&mut editor, &format!("Open({:?})", files.dressing));
    for taken in ["post", "beam", "gate"] {
        let asked = format!(r#"AddEntryAs(path: "placements", id: "{taken}")"#);
        let refused = editor.run(Command::parse(&asked).expect("a command"));
        assert!(refused.is_err(), "{taken} is taken: {refused:?}");
    }
    files.run(&mut editor, r#"AddEntry("lights"), SaveAll"#);
    let lights = files.layer(&files.dressing).lights;
    assert_eq!(lights.len(), 1);
    let fresh = &lights[0].id;
    assert!(!["post", "lamp", "gate", "crate", "beam"].contains(&fresh.as_str()), "{fresh}");
    let refused = editor.run(Command::parse(r#"AddEntry("volumes")"#).expect("a command"));
    assert!(refused.is_err(), "a layer has no volumes: {refused:?}");
    // A copy in the layer of its gate: in the layer, with a fresh ID and a copy of its collider.
    files.run(&mut editor, &format!("Open({:?})", files.zone));
    files.run(
        &mut editor,
        r#"SelectObjects([(document: "z/dressing.zonelayer.ron", path: "placements[\"gate\"]")])"#,
    );
    let refused = editor.run(Command::parse(r#"DuplicateAs(["lamp"])"#).expect("a command"));
    assert!(refused.is_err(), "the zone's light has it: {refused:?}");
    files.run(&mut editor, r#"DuplicateAs(["gate-copy"]), SaveAll"#);
    let layer = files.layer(&files.dressing);
    let copy = layer.placements.last().expect("the copy");
    assert_eq!((copy.id.as_str(), &copy.colliders[..]), ("gate-copy", &["gate-2".to_owned()][..]));
    assert!(files.colliders().colliders.iter().any(|entry| entry.name == "gate-2"), "its collider copied");
    assert_eq!(files.disk()[0], ZONE, "the zone's own as they were");
}

/// Save from the zone's pane saves what was edited in its open layers, and what that moved in the colliders, as
/// Save All does: a drag of the dressing's gate is on disk without Save All.
#[test]
fn save_from_the_zone_saves_its_layers() {
    let files = Files::new("save");
    let mut editor = files.editor();
    files.run(
        &mut editor,
        r#"SelectObjects([(document: "z/dressing.zonelayer.ron", path: "placements[\"gate\"]")])"#,
    );
    files.run(
        &mut editor,
        &format!(
            "Grab(handle: Move(X), {}), DragTo({}), Save",
            ray_through(Vec3::new(6.5, 0.0, 0.0)),
            ray_through(Vec3::new(8.5, 0.0, 0.0))
        ),
    );
    assert_eq!(files.layer(&files.dressing).placements[0].at, [8.0, 0.0, 0.0], "the layer saved");
    let colliders = files.colliders();
    let collider = colliders.colliders.iter().find(|entry| entry.name == "gate").expect("the gate's");
    assert_eq!(collider.position, [10.0, 1.0, 0.0], "with the collider it moved");
    assert_eq!(files.disk()[0], ZONE, "the zone as it was");
    let saved = files.disk();
    files.run(&mut editor, &format!("DragTo({}), End, Save", ray_through(Vec3::new(9.5, 0.0, 0.0))));
    assert_ne!(files.disk(), saved);
    files.run(&mut editor, "Undo, Save");
    assert_eq!(files.disk(), saved, "saving split the drag into two steps");
    files.run(&mut editor, "Undo, Save");
    assert_eq!(files.disk(), [ZONE, DRESSING, NIGHT, COLLIDERS].map(str::to_owned));
}

/// The zone and its layers keep one history: an undo mid-drag of a layer's object takes the drag back, not the
/// zone's step before it; and a redo a later edit of the zone made stale is gone from the layer too.
#[test]
fn a_zone_and_its_layers_keep_one_history() {
    let files = Files::new("history");
    let mut editor = files.editor();
    files.run(
        &mut editor,
        r#"SelectObjects([(document: "z/square.zone.ron", path: "placements[\"post\"]")]),
           MoveToLayer(Some("dressing.zonelayer.ron"))"#,
    );
    files.run(
        &mut editor,
        &format!(
            "Grab(handle: Move(X), {}), DragTo({}), Undo, End, SaveAll",
            ray_through(Vec3::new(0.5, 3.0, 0.0)),
            ray_through(Vec3::new(2.5, 3.0, 0.0))
        ),
    );
    let layer = files.layer(&files.dressing);
    assert_eq!(layer.placements.len(), 2, "the move stays");
    assert_eq!(layer.placements[1].at, [0.0, 3.0, 0.0], "the drag went");
    assert_eq!(files.disk()[3], COLLIDERS, "with its collider");

    // Undo the move, edit the zone, undo that: the redo is the zone's edit, and the move's is gone from both.
    files.run(
        &mut editor,
        &format!(
            r#"Undo, SelectObjects([(document: "z/square.zone.ron", path: "placements[\"post\"]")]),
               Grab(handle: Move(X), {}), DragTo({}), End, Undo, Redo, Redo, SaveAll"#,
            ray_through(Vec3::new(0.5, 3.0, 0.0)),
            ray_through(Vec3::new(2.5, 3.0, 0.0))
        ),
    );
    let zone = files.zone();
    assert_eq!(zone.placements.len(), 1, "the post the zone's own again");
    assert_eq!(zone.placements[0].at, [2.0, 3.0, 0.0], "its drag in the zone redone");
    assert_eq!(files.disk()[1], DRESSING, "and the layer as it was");
}

/// A new step in the zone lets go of a layer's redo at once, whichever document is current at the redo: an ID
/// renamed in the layer and undone, then the zone's post renamed to it, leaves the layer nothing to redo (M6 T8b).
#[test]
fn a_new_step_in_the_zone_lets_go_of_a_layers_redo() {
    let files = Files::new("redo_gone");
    let mut editor = files.editor();
    files.run(
        &mut editor,
        r#"Open("z/dressing.zonelayer.ron"), SetProperty(path: "placements[\"gate\"].id", value: "\"north\""), Undo,
           Open("z/square.zone.ron"), SetProperty(path: "placements[\"post\"].id", value: "\"north\""),
           Open("z/dressing.zonelayer.ron"), Redo, SaveAll"#,
    );
    assert_eq!(files.disk()[1], DRESSING, "the layer's rename isn't redone");
    assert_eq!(files.zone().placements[0].id, "north", "the zone's stays");
}

/// Undo and Redo go by the zone's and its layers' one history from any of them (M6 T8b): three steps across a
/// layer and the zone, all undone from the layer and all redone from the zone, each comes back.
#[test]
fn undo_and_redo_go_by_one_history_from_the_zone_or_a_layer() {
    let files = Files::new("one_history");
    let mut editor = files.editor();
    files.run(
        &mut editor,
        r#"Open("z/dressing.zonelayer.ron"), SetProperty(path: "instances[\"crate\"].at[2]", value: "7.0"),
           Open("z/square.zone.ron"), SetProperty(path: "lights[\"lamp\"].intensity", value: "5.0"),
           Open("z/dressing.zonelayer.ron"), SetProperty(path: "instances[\"crate\"].at[2]", value: "8.0"),
           Undo, Undo, Undo, SaveAll"#,
    );
    assert_eq!(files.disk(), [ZONE, DRESSING, NIGHT, COLLIDERS].map(str::to_owned), "all three undone");
    files.run(&mut editor, r#"Open("z/square.zone.ron"), Redo, Redo, Redo, SaveAll"#);
    assert_eq!(files.layer(&files.dressing).instances[0].at, [-6.0, 0.0, 8.0], "the crate's both redone");
    assert_eq!(files.zone().lights[0].intensity, 5.0, "and the lamp's");
}

/// A drag of the zone's own lets go of a layer's drag undone, though the step is undone and redone from the
/// colliders and the zone after (M6 T8b): nothing of the layer's comes back, and nothing is refused.
#[test]
fn a_zone_drag_lets_go_of_a_layer_drag_undone() {
    let files = Files::new("drags");
    let mut editor = files.editor();
    files.run(
        &mut editor,
        &format!(
            r#"SelectObjects([(document: "z/dressing.zonelayer.ron", path: "placements[\"gate\"]")]),
               Grab(handle: Move(X), {}), DragTo({}), End, Undo,
               SelectObjects([(document: "z/square.zone.ron", path: "placements[\"post\"]")]),
               Grab(handle: Move(X), {}), DragTo({}), End,
               Open("z/square.colliders.ron"), Undo, Open("z/square.zone.ron"), Redo, Redo, SaveAll"#,
            ray_through(Vec3::new(6.5, 0.0, 0.0)),
            ray_through(Vec3::new(8.5, 0.0, 0.0)),
            ray_through(Vec3::new(0.5, 3.0, 0.0)),
            ray_through(Vec3::new(2.5, 3.0, 0.0))
        ),
    );
    assert_eq!(files.zone().placements[0].at, [2.0, 3.0, 0.0], "the post's drag redone");
    assert_eq!(files.disk()[1], DRESSING, "the gate's not");
}

/// Two documents of a zone sharing an ID, as a clean merge of two moves of one entry leaves them, don't hold back
/// an edit that brings in no ID of another's (M6 T8b): a rename and a removal elsewhere go; a new ID another
/// document has is refused.
#[test]
fn an_id_two_documents_share_holds_back_only_an_edit_bringing_one_in() {
    let files = Files::new("shared_id");
    let lamp = r#"lights: [(id: "lamp", position: (6.0, 2.0, 0.0), color: (1.0, 1.0, 1.0), intensity: 4.0, range: 3.0)],
        instances:"#;
    fs::write(&files.dressing, DRESSING.replace("instances:", lamp)).expect("written");
    let mut editor = files.editor();
    files.run(
        &mut editor,
        r#"Open("z/dressing.zonelayer.ron"), SetProperty(path: "instances[\"crate\"].id", value: "\"barrel\""),
           RemoveEntry("instances[\"barrel\"]"), SaveAll"#,
    );
    let layer = files.layer(&files.dressing);
    assert!(layer.instances.is_empty(), "the rename and the removal both went");
    assert_eq!(layer.lights[0].id, "lamp", "the shared ID stays");
    let refused = editor.run(
        Command::parse(r#"SetProperty(path: "placements[\"gate\"].id", value: "\"post\"")"#)
            .expect("a command"),
    );
    assert!(refused.as_ref().is_err_and(|why| why.contains("`post`")), "the zone's: {refused:?}");
}

/// A problem's row on a layer's entry, its zone open, goes to the zone and selects the entry in the layer; one on
/// a field of the layer outside its entries opens the layer itself at the field (M6 T8b).
#[test]
fn a_problem_row_on_a_layer_goes_to_its_zone_only_for_an_entry() {
    let files = Files::new("problem_row");
    let mut editor = files.editor();
    files
        .run(&mut editor, r#"SelectField((document: "z/dressing.zonelayer.ron", path: "placements[0].at"))"#);
    let current = editor.current().map(|file| file.file_name());
    assert_eq!(current.as_deref(), Some("square.zone.ron"), "shown in the zone");
    let dressing = files.id_of(&files.dressing);
    assert_eq!(selected(&editor), [(dressing, r#"placements["gate"]"#.to_owned())], "selected in the layer");
    files.run(&mut editor, r#"SelectField((document: "z/dressing.zonelayer.ron", path: "placements"))"#);
    let current = editor.current().map(|file| file.file_name());
    assert_eq!(current.as_deref(), Some("dressing.zonelayer.ron"), "the layer itself");
    let field = editor.selected_field().map(|field| (field.document, field.path.to_string()));
    assert_eq!(field, Some((dressing, "placements".to_owned())), "at its field");
}

/// Save and close of a zone saves what Save does, a layer's drag's collider too, and closes the zone with its
/// layers (M6 T8b).
#[test]
fn save_and_close_saves_a_layers_drag_and_its_collider() {
    let files = Files::new("save_and_close");
    let mut editor = files.editor();
    files.run(
        &mut editor,
        &format!(
            r#"SelectObjects([(document: "z/dressing.zonelayer.ron", path: "placements[\"gate\"]")]),
               Grab(handle: Move(X), {}), DragTo({}), End, Open("z/square.zone.ron"), Close, SaveAndClose"#,
            ray_through(Vec3::new(6.5, 0.0, 0.0)),
            ray_through(Vec3::new(8.5, 0.0, 0.0))
        ),
    );
    assert_eq!(files.layer(&files.dressing).placements[0].at, [8.0, 0.0, 0.0], "the drag saved");
    let colliders = files.colliders();
    let collider = colliders.colliders.iter().find(|entry| entry.name == "gate").expect("the gate's");
    assert_eq!(collider.position, [10.0, 1.0, 0.0], "with its collider, carried as far");
    assert_eq!(editor.documents().ids().count(), 0, "the zone, its layers and its colliders all closed");
}

/// Save of a zone writes all of what saves with it or none (M6 T8b): a layer changed on disk under its edits
/// refuses the save by the layer's name, and the zone and the colliders its drag moved stay as they were on disk.
#[test]
fn a_save_one_document_of_would_refuse_writes_none() {
    let files = Files::new("all_or_none");
    let mut editor = files.editor();
    files.run(
        &mut editor,
        &format!(
            r#"Open("z/dressing.zonelayer.ron"), SetProperty(path: "instances[\"crate\"].at[2]", value: "7.0"),
               Open("z/square.zone.ron"), SelectObjects([(document: "z/square.zone.ron", path: "placements[\"post\"]")]),
               Grab(handle: Move(X), {}), DragTo({}), End"#,
            ray_through(Vec3::new(0.5, 3.0, 0.0)),
            ray_through(Vec3::new(2.5, 3.0, 0.0))
        ),
    );
    fs::write(&files.dressing, DRESSING.replace("dressing", "dressing, a teammate's"))
        .expect("changed on disk");
    let refused = editor.run(Command::parse("Save").expect("a command"));
    assert!(refused.as_ref().is_err_and(|why| why.contains("dressing.zonelayer.ron")), "{refused:?}");
    assert_eq!(files.disk()[0], ZONE, "the zone not written");
    assert_eq!(files.disk()[3], COLLIDERS, "nor its colliders");
}

/// `path` as the editor's messages write it: with the system's own separator throughout.
fn shown(path: &Path) -> String {
    path.components().collect::<PathBuf>().display().to_string()
}

#[test]
fn save_all_keeps_a_move_together_and_saves_unrelated_edits() {
    for source in [true, false] {
        let files = Files::new("all_groups");
        let mut editor = files.editor();
        files.run(
            &mut editor,
            r#"SelectPlacement(Some("post")), MoveToLayer(Some("dressing.zonelayer.ron"))"#,
        );
        let other = files.dir.write("z/other.colliders.ron", COLLIDERS);
        files.run(
            &mut editor,
            r#"Open("z/other.colliders.ron"), SetProperty(path: "colliders[0].position[1]", value: "7.0")"#,
        );
        let changed = if source { &files.zone } else { &files.dressing };
        fs::write(changed, format!("// external\n{}", fs::read_to_string(changed).expect("a file")))
            .expect("a change");
        let before = files.disk();
        let why = editor.run(Command::SaveAll).expect_err("the conflict");
        assert!(why.contains("1 saved, 2 failed") && why.contains(&shown(changed)), "{why}");
        assert!(!why.contains("nothing was saved"));
        assert_eq!(files.disk(), before);
        assert_ne!(fs::read_to_string(other).expect("unrelated"), COLLIDERS);
        files.run(&mut editor, "Quit");
        let why = editor.run(Command::SaveAndQuit).expect_err("still in conflict");
        assert!(why.contains("0 saved, 2 failed"), "{why}");
        assert!(!editor.may_quit());
        assert_eq!(files.disk(), before);
    }
}

fn recovered_move(files: &Files) -> Editor {
    let journal = files.dir.0.join("journal");
    let mut editor = files.editor();
    editor.keep_journal_at(&journal);
    files.run(&mut editor, r#"SetProperty(path: "placements[\"post\"].at[0]", value: "2.0")"#);
    drop(editor);

    let mut editor = files.editor();
    editor.keep_journal_at(&journal);
    for path in [&files.zone, &files.colliders] {
        editor.run(Command::Recover(path.clone())).expect("recover");
    }
    assert_eq!(editor.documents().dirty().len(), 2);
    editor
}

#[test]
fn a_recovered_placement_and_collider_save_together_from_either_file() {
    for from_zone in [true, false] {
        let files = Files::new("recovered_move");
        let mut editor = recovered_move(&files);
        if from_zone {
            editor.run(Command::Open(files.zone.clone())).expect("zone");
        }
        editor.run(Command::Save).expect("save the pair");
        assert_eq!(files.zone().placements[0].at[0], 2.0);
        assert_eq!(files.colliders().colliders[0].position[0], 2.0);
        assert!(editor.documents().dirty().is_empty());
    }
}

#[test]
fn either_conflict_blocks_both_halves_of_a_recovered_move() {
    for in_zone in [true, false] {
        let files = Files::new("recovered_conflict");
        let mut editor = recovered_move(&files);
        let changed = if in_zone { &files.zone } else { &files.colliders };
        fs::write(changed, format!("// external\n{}", fs::read_to_string(changed).expect("source")))
            .expect("external change");
        let before = files.disk();
        for command in [Command::SaveAll, Command::Save] {
            let why = editor.run(command).expect_err("blocked");
            assert!(why.contains(&shown(changed)), "{why}");
            assert_eq!(files.disk(), before);
            assert_eq!(editor.documents().dirty().len(), 2);
        }
    }
}

/// An edit that lets a claimed collider go asks every layer open, since another may still claim it; one that
/// lets none go doesn't (M6 T8b).
#[test]
fn letting_a_collider_go_asks_every_layer_open() {
    let files = Files::new("release");
    fs::remove_file(&files.night).expect("removed");
    let mut editor = files.editor();
    let refused = editor.run(Command::parse(r#"RemoveEntry("placements[\"post\"]")"#).expect("a command"));
    assert!(refused.as_ref().is_err_and(|why| why.contains("night.zonelayer.ron")), "{refused:?}");
    files.run(&mut editor, r#"RemoveEntry("lights[\"lamp\"]"), SaveAll"#);
    assert!(files.zone().lights.is_empty(), "a light claims nothing");
    assert_eq!(files.zone().placements.len(), 1, "the post stays");
}

/// A problem's row on a layer that doesn't read opens the layer itself at the field, as the text has it (M6 T8b).
#[test]
fn a_problem_row_on_a_layer_that_doesnt_read_opens_the_layer() {
    let files = Files::new("unread_row");
    fs::write(&files.dressing, DRESSING.replace("placements: [", "placements: [[")).expect("written");
    let mut editor = files.editor();
    files
        .run(&mut editor, r#"SelectField((document: "z/dressing.zonelayer.ron", path: "placements[0].at"))"#);
    let current = editor.current().map(|file| file.file_name());
    assert_eq!(current.as_deref(), Some("dressing.zonelayer.ron"), "the layer itself");
    let field = editor.selected_field().map(|field| (field.document, field.path.to_string()));
    assert_eq!(field, Some((files.id_of(&files.dressing), "placements[0].at".to_owned())), "at the field");
}

/// Closing a zone leaves open a layer another open zone names (M6 T8b).
#[test]
fn closing_a_zone_keeps_a_layer_another_names() {
    let files = Files::new("two_zones");
    files.dir.write("z/other.zone.ron", &ZONE.replace(r#", "lights/night.zonelayer.ron""#, ""));
    let mut editor = files.editor();
    files.run(&mut editor, r#"Open("z/other.zone.ron"), Open("z/square.zone.ron"), Close"#);
    let open: Vec<AssetId> = editor.documents().ids().collect();
    assert!(open.contains(&files.id_of(&files.dressing)), "the other zone's layer stays");
    assert!(!open.contains(&files.id_of(&files.night)), "its own goes");
}

/// A zone opened again tries again a layer that wouldn't open (M6 T8b).
#[test]
fn a_zone_opened_again_retries_its_layers() {
    let files = Files::new("retry");
    fs::remove_file(&files.night).expect("removed");
    let mut editor = files.editor();
    let has_beam = |editor: &mut Editor| {
        editor.zone_objects().is_some_and(|objects| objects.objects.iter().any(|object| object.key == "beam"))
    };
    assert!(!has_beam(&mut editor), "the layer isn't there");
    files.dir.write("z/lights/night.zonelayer.ron", NIGHT);
    files.run(&mut editor, r#"Close, Open("z/square.zone.ron")"#);
    assert!(has_beam(&mut editor), "opened again, it opened the layer");
}

/// The top bar's Undo and Redo name the family's steps from a layer, and mid-drag Undo names the drag and Redo
/// nothing (M6 T8b).
#[test]
fn the_top_bar_names_the_familys_steps() {
    let files = Files::new("labels");
    let mut editor = files.editor();
    files.run(
        &mut editor,
        r#"SetProperty(path: "lights[\"lamp\"].intensity", value: "5.0"), Open("z/dressing.zonelayer.ron")"#,
    );
    let (undo, redo) = editor.history_labels();
    assert!(undo.is_some(), "the zone's step, from the layer");
    assert_eq!(redo, None);
    files.run(&mut editor, "Undo");
    assert_eq!(editor.history_labels(), (None, undo.clone()), "undone, it's the redo");
    files.run(
        &mut editor,
        &format!(
            r#"Open("z/square.zone.ron"), SelectObjects([(document: "z/dressing.zonelayer.ron", path: "placements[\"gate\"]")]),
               Grab(handle: Move(X), {}), DragTo({})"#,
            ray_through(Vec3::new(6.5, 0.0, 0.0)),
            ray_through(Vec3::new(8.5, 0.0, 0.0))
        ),
    );
    let (dragging, redo) = editor.history_labels();
    assert!(dragging.is_some() && dragging != undo, "the drag: {dragging:?}");
    assert_eq!(redo, None, "which lets go of the redo");
    files.run(&mut editor, "End");
    assert_eq!(editor.history_labels(), (dragging, None), "the drag's step, ended");
}

/// An ID typed that an entry of a layer has is refused, since an ID names one thing in the zone. A layer the zone
/// starts naming opens; one that can't is said, the rest open, and while it isn't open an edit that must know every
/// ID of the zone is refused by its name.
#[test]
fn a_named_layer_opens_and_one_that_cant_holds_back_new_ids() {
    let files = Files::new("unopened");
    let mut editor = files.editor();
    let set_id = |id: &str| format!(r#"SetProperty(path: "placements[\"post\"].id", value: "\"{id}\"")"#);
    let refused = editor.run(Command::parse(&set_id("gate")).expect("a command"));
    assert!(refused.as_ref().is_err_and(|why| why.contains("`gate`")), "the dressing's: {refused:?}");
    files.dir.write("z/late.zonelayer.ron", &NIGHT.replace("beam", "late"));
    files.run(
        &mut editor,
        r#"SetProperty(path: "layers", value: "[\"dressing.zonelayer.ron\", \"lights/night.zonelayer.ron\", \"late.zonelayer.ron\", \"gone.zonelayer.ron\"]")"#,
    );
    let objects = editor.zone_objects().expect("a zone");
    assert!(objects.objects.iter().any(|object| object.key == "late"), "the layer it started naming opened");
    let refused = editor.run(Command::parse(&set_id("fresh")).expect("a command"));
    assert!(
        refused.as_ref().is_err_and(|why| why.contains("gone.zonelayer.ron")),
        "a layer not open holds back a new ID: {refused:?}"
    );
}

/// A drag's frames with layers open mark, pick and hold the gizmo as making it all anew does (M6 T12): the zone's
/// own post, the dressing's gate while the dressing is hidden, the gate again once it shows, and the zone's own lamp
/// with the dressing hidden (listed after the gate and the crate, so its place among what's marked isn't its place
/// among them all), each dragged three frames with a pass after each, then the objects compared with an editor that
/// opens the saved files. A quick path that followed a move with a layer open would leave the zone whole, and so
/// the gizmo, where the post was, and would move the wrong mark for the lamp.
#[test]
fn a_drag_with_a_layer_open_marks_and_picks_as_making_it_anew_does() {
    let files = Files::new("drag_anew");
    let mut editor = files.editor();
    let drag = |document: &str, entry: &str, at: Vec3| {
        let frames: Vec<String> = (1..=3)
            .map(|frame| {
                format!(
                    "DragTo({}), Idle(passes: 1, width: 64, height: 64)",
                    ray_through(at + Vec3::X * (0.5 + frame as f32))
                )
            })
            .collect();
        format!(
            r#"SelectObjects([(document: "{document}", path: "{entry}")]), Grab(handle: Move(X), {}), {}, End"#,
            ray_through(at + Vec3::X * 0.5),
            frames.join(", ")
        )
    };
    let anew = |editor: &mut Editor, hidden: bool| {
        files.run(editor, "SaveAll");
        let mut fresh = files.editor();
        if hidden {
            files.run(&mut fresh, r#"ShowLayer(layer: "dressing.zonelayer.ron", shown: false)"#);
        }
        assert_eq!(editor.zone_objects(), fresh.zone_objects(), "marked as making it all anew marks");
    };
    let dressing = files.id_of(&files.dressing);
    let camera = ViewCamera::of(&CameraData::look_at(EYE, Vec3::ZERO, Vec3::Y, 0.8, 1.6, 0.1));
    let gizmo_at = |editor: &mut Editor| editor.gizmo_seen(&camera).expect("a gizmo").origin;

    // The zone's own post, with both layers open: its gizmo goes with it.
    files.run(&mut editor, &drag("z/square.zone.ron", r#"placements[\"post\"]"#, Vec3::new(0.0, 3.0, 0.0)));
    assert_eq!(gizmo_at(&mut editor), Vec3::new(3.0, 3.0, 0.0), "the gizmo where the post went");
    assert_eq!(files.zone().placements[0].at, [0.0, 3.0, 0.0], "not saved yet");
    anew(&mut editor, false);
    assert_eq!(files.zone().placements[0].at, [3.0, 3.0, 0.0], "dragged 3 m along X");
    files.run(&mut editor, &pick_at(Vec3::new(3.0, 3.0, 0.0)));
    assert_eq!(selected(&editor), [(files.id_of(&files.zone), r#"placements["post"]"#.to_owned())]);

    // The dressing's gate, hidden: dragged where nothing marks or picks it.
    files.run(&mut editor, r#"ShowLayer(layer: "dressing.zonelayer.ron", shown: false)"#);
    files.run(
        &mut editor,
        &drag("z/dressing.zonelayer.ron", r#"placements[\"gate\"]"#, Vec3::new(6.0, 0.0, 0.0)),
    );
    anew(&mut editor, true);
    assert_eq!(files.layer(&files.dressing).placements[0].at, [9.0, 0.0, 0.0], "dragged in the layer");
    files.run(&mut editor, &pick_at(Vec3::new(9.0, 0.0, 0.0)));
    assert!(editor.selection().is_empty(), "hidden, not picked: {:?}", selected(&editor));

    // Shown again, and dragged on: marked and picked where it went.
    files.run(&mut editor, r#"ShowLayer(layer: "dressing.zonelayer.ron", shown: true)"#);
    files.run(
        &mut editor,
        &drag("z/dressing.zonelayer.ron", r#"placements[\"gate\"]"#, Vec3::new(9.0, 0.0, 0.0)),
    );
    anew(&mut editor, false);
    files.run(&mut editor, &pick_at(Vec3::new(12.0, 0.0, 0.0)));
    assert_eq!(selected(&editor), [(dressing, r#"placements["gate"]"#.to_owned())], "picked where it went");
    files.run(&mut editor, &pick_at(Vec3::new(9.0, 0.0, 0.0)));
    assert!(editor.selection().is_empty(), "and not where it was: {:?}", selected(&editor));

    // The zone's own lamp, with the dressing hidden: marked, picked and held where it went.
    files.run(&mut editor, r#"ShowLayer(layer: "dressing.zonelayer.ron", shown: false)"#);
    files.run(&mut editor, &drag("z/square.zone.ron", r#"lights[\"lamp\"]"#, Vec3::new(0.0, 2.0, 6.0)));
    assert_eq!(gizmo_at(&mut editor), Vec3::new(3.0, 2.0, 6.0), "the gizmo where the lamp went");
    anew(&mut editor, true);
    assert_eq!(files.zone().lights[0].position, [3.0, 2.0, 6.0], "dragged 3 m along X");
    files.run(&mut editor, &pick_at(Vec3::new(3.0, 2.0, 6.0)));
    assert_eq!(
        selected(&editor),
        [(files.id_of(&files.zone), r#"lights["lamp"]"#.to_owned())],
        "where it went"
    );
    files.run(&mut editor, &pick_at(Vec3::new(0.0, 2.0, 6.0)));
    assert!(editor.selection().is_empty(), "and not where it was: {:?}", selected(&editor));
}

/// Closing a zone closes what a step joined to it only if the author didn't open it (M6 T8b): a step across the
/// zone, a colliders file the author opened and one a step opened leaves the first open with its edits, named by
/// the close's question, and closes the second with the zone.
#[test]
fn closing_a_zone_keeps_what_a_step_joined_that_the_author_opened() {
    let files = Files::new("joined_by_hand");
    let kept = files.dir.write("z/kept.colliders.ron", COLLIDERS);
    let loose = files.dir.write("z/loose.colliders.ron", COLLIDERS);
    let mut editor = files.editor();
    files.run(&mut editor, r#"Open("z/kept.colliders.ron"), Open("z/square.zone.ron")"#);
    let zone = files.id_of(&files.zone);
    let kept_id = files.id_of(&kept);
    let set = editor.documents_mut();
    let loose_id = sapphire_document::Kind::Colliders.open(set, &loose).expect("a step opens it");
    set.begin_gesture("tie them");
    let paths = [
        (zone, "lights[0].intensity", "5.0"),
        (kept_id, "colliders[0].position[0]", "1.0"),
        (loose_id, "colliders[0].position[0]", "2.0"),
    ];
    for (id, path, value) in paths {
        let path = path.parse().expect("a path");
        set.edit(id).expect("open").set_ron("tie them", &path, value).expect("set");
    }
    set.end_gesture();
    files.run(&mut editor, "Close");
    let note = editor.closing_note().expect("it names what stays");
    assert!(note.contains("kept.colliders.ron") && !note.contains("loose"), "{note}");
    files.run(&mut editor, "CloseWithoutSaving");
    let open: Vec<AssetId> = editor.documents().ids().collect();
    assert!(open.contains(&kept_id), "opened by hand, it stays");
    assert!(editor.documents().is_dirty(kept_id), "with its edits");
    assert!(!open.contains(&loose_id), "opened by the step, it closes with the zone");
    assert!(!open.contains(&zone), "the zone closed");
    assert_eq!(fs::read_to_string(&files.zone).expect("the zone"), ZONE, "nothing saved");
}

#[test]
fn a_changed_collider_sidecar_refuses_the_whole_save() {
    let files = Files::new("changed_sidecar");
    let mut editor = files.editor();
    let before = files.disk();
    files.run(&mut editor, r#"SetProperty(path: "placements[\"post\"].at[0]", value: "2.0")"#);
    for meta in [COLLIDERS_META.replace("6a1f", "7a1f"), String::from("()")] {
        files.dir.write("z/square.colliders.ron.meta", &meta);
        for command in ["Save", "SaveAll"] {
            assert!(editor.run(Command::parse(command).expect("command")).is_err());
            assert_eq!(files.disk(), before);
        }
    }
    files.dir.write("z/square.colliders.ron.meta", COLLIDERS_META);
    files.run(&mut editor, "Save");
    assert_eq!(files.zone().placements[0].at[0], 2.0);
    assert_eq!(files.colliders().colliders[0].position[0], 2.0);
}

#[test]
fn closing_one_layer_rolls_back_the_move_whole_or_keeps_both_open() {
    for later in [false, true] {
        let files = Files::new("close_layer");
        let mut editor = files.editor();
        files.run(
            &mut editor,
            r#"SelectPlacement(Some("post")), MoveToLayer(Some("dressing.zonelayer.ron"))"#,
        );
        if later {
            files.run(&mut editor, r#"SetProperty(path: "lights[0].intensity", value: "9.0")"#);
        }
        files.run(&mut editor, r#"Open("z/dressing.zonelayer.ron"), Close"#);
        assert!(editor.closing_note().expect("a question").contains("move to a layer"));
        if later {
            let why = editor.run(Command::CloseWithoutSaving).expect_err("a later edit");
            assert!(why.contains("intensity"), "{why}");
            assert_eq!(editor.documents().dirty().len(), 2);
            files.run(&mut editor, "SaveAndClose");
            assert!(files.zone().placements.is_empty());
            let layer = files.layer(&files.dressing);
            assert_eq!(layer.placements.len(), 2);
            assert_eq!(layer.placements[1].colliders, ["post"]);
        } else {
            files.run(&mut editor, r#"CloseWithoutSaving, Open("z/square.zone.ron"), Save"#);
            assert_eq!(files.disk(), [ZONE, DRESSING, NIGHT, COLLIDERS]);
            assert!(editor.documents().dirty().is_empty());
        }
    }
}

fn interrupt_layer_move(files: &Files) {
    let mut editor = files.editor();
    editor.keep_journal_at(&files.dir.0.join("journal"));
    files.run(&mut editor, r#"SelectPlacement(Some("post")), MoveToLayer(Some("dressing.zonelayer.ron"))"#);
}

fn run_recovery_script(files: &Files, commands: &str) {
    use sapphire_editor::cli::{RunArgs, run_script};
    let script = files.dir.0.join(format!("recover{SCRIPT_SUFFIX}"));
    fs::write(&script, format!("(version:1,commands:[{commands}])")).expect("script");
    let journal = Some(files.dir.0.join("journal"));
    run_script(Options::default(), &RunArgs { script, journal, capture: None }).expect("script runs");
}

#[test]
fn moving_through_a_clean_layer_keeps_both_undo_steps_across_recovery() {
    for action in ["SaveAll", "Undo, SaveAll", "Close, CloseWithoutSaving, SaveAll"] {
        let files = Files::new("chain_recovery");
        let journal = files.dir.0.join("journal");
        let mut editor = files.editor();
        editor.keep_journal_at(&journal);
        files.run(
            &mut editor,
            r#"SelectPlacement(Some("post")),MoveToLayer(Some("dressing.zonelayer.ron")),
            MoveToLayer(Some("lights/night.zonelayer.ron"))"#,
        );
        assert!(!editor.documents().is_dirty(files.id_of(&files.dressing)));
        drop(editor);
        if action == "SaveAll" {
            run_recovery_script(
                &files,
                r#"Recover("z/dressing.zonelayer.ron"), SetProperty(path:"instances[0].at[0]",value:"-7.0")"#,
            );
        } else {
            run_recovery_script(&files, r#"Recover("z/dressing.zonelayer.ron")"#);
        }
        let before = files.disk();
        let mut editor = files.editor();
        editor.keep_journal_at(&journal);
        assert_eq!(editor.journal().expect("journal").offers().len(), 3);
        files.run(&mut editor, r#"Recover("z/square.zone.ron"),Recover("z/dressing.zonelayer.ron")"#);
        editor.run(Command::SaveAll).expect_err("the final destination is still missing");
        assert_eq!(files.disk(), before);
        files.run(&mut editor, r#"Recover("z/lights/night.zonelayer.ron")"#);
        files.run(&mut editor, action);
        let counts = [&files.dressing, &files.night].map(|path| {
            files.layer(path).placements.iter().filter(|placement| placement.id == "post").count()
        });
        assert!(files.zone().placements.is_empty());
        assert_eq!(counts, if action == "SaveAll" { [0, 1] } else { [1, 0] });
        if action == "SaveAll" {
            assert_eq!(files.layer(&files.dressing).instances[0].at[0], -7.0);
        }
        assert_eq!(editor.journal().expect("journal").stats().entries, 0);
    }
}

#[test]
fn an_unrelated_offer_cannot_replace_a_clean_intermediate_layer() {
    let files = Files::new("competing_layer");
    let journal = files.dir.0.join("journal");
    let mut editor = files.editor();
    editor.keep_journal_at(&journal);
    files.run(
        &mut editor,
        r#"Open("z/dressing.zonelayer.ron"), SetProperty(path:"instances[0].at[0]",value:"-7.0")"#,
    );
    drop(editor);
    let mut editor = files.editor();
    editor.keep_journal_at(&journal);
    let other = editor.journal().expect("journal").offer(&files.dressing).expect("other edit").key.clone();
    files.run(
        &mut editor,
        r#"SelectPlacement(Some("post")), MoveToLayer(Some("dressing.zonelayer.ron")),
        MoveToLayer(Some("lights/night.zonelayer.ron"))"#,
    );
    editor.run(Command::RecoverOffer(other.clone())).expect_err("the layer holds two pending moves");
    files.run(&mut editor, "SaveAll");
    assert_eq!(files.layer(&files.night).placements[0].id, "post");
    assert!(editor.journal().expect("journal").by_key(&other).is_some());
}

#[test]
fn branching_after_undoing_a_saved_move_cannot_discard_one_side() {
    for movement in [
        r#"SelectPlacement(Some("post")), MoveToLayer(Some("dressing.zonelayer.ron"))"#,
        r#"SelectPlacement(Some("gate")), MoveToLayer(None)"#,
    ] {
        let files = Files::new("branch_saved");
        let mut editor = files.editor();
        files.run(&mut editor, movement);
        files.run(
            &mut editor,
            r#"SaveAll, Undo, SetProperty(path:"lights[0].intensity",value:"5.0"),
            Open("z/dressing.zonelayer.ron"), Close"#,
        );
        editor.run(Command::CloseWithoutSaving).expect_err("the redo step was lost");
        files.run(&mut editor, "SaveAndClose");
        assert_eq!(
            files.disk(),
            [
                ZONE.replace("intensity: 4.0", "intensity: 5.0"),
                DRESSING.to_owned(),
                NIGHT.to_owned(),
                COLLIDERS.to_owned()
            ]
        );
    }
}

#[test]
fn branching_after_undoing_an_unsaved_move_keeps_the_next_edits_independent() {
    let files = Files::new("branch_unsaved");
    let mut editor = files.editor();
    editor.keep_journal_at(&files.dir.0.join("journal"));
    files.run(
        &mut editor,
        r#"SelectPlacement(Some("post")), MoveToLayer(Some("dressing.zonelayer.ron")), Undo,
        SetProperty(path:"lights[0].intensity",value:"5.0"), Open("z/dressing.zonelayer.ron"),
        SetProperty(path:"instances[0].at[0]",value:"-7.0")"#,
    );
    drop(editor);
    run_recovery_script(
        &files,
        r#"Recover("z/square.zone.ron"), Recover("z/dressing.zonelayer.ron"), SaveAll"#,
    );
    assert_eq!(files.zone().lights[0].intensity, 5.0);
    assert_eq!(files.layer(&files.dressing).instances[0].at[0], -7.0);
}

#[test]
fn undoing_a_saved_chain_keeps_the_reverse_moves_together() {
    for (commands, twice) in [("Save, Undo", false), ("SaveAll, Undo", false), ("SaveAll, Undo, Undo", true)]
    {
        let files = Files::new("saved_chain");
        let journal = files.dir.0.join("journal");
        let mut editor = files.editor();
        editor.keep_journal_at(&journal);
        files.run(
            &mut editor,
            r#"SelectPlacement(Some("post")), MoveToLayer(Some("dressing.zonelayer.ron")),
            MoveToLayer(Some("lights/night.zonelayer.ron"))"#,
        );
        files.run(&mut editor, commands);
        drop(editor);
        let before = files.disk();
        assert_eq!(files.layer(&files.night).placements[0].id, "post");
        let mut editor = files.editor();
        editor.keep_journal_at(&journal);
        files.run(&mut editor, r#"Recover("z/lights/night.zonelayer.ron")"#);
        editor.run(Command::SaveAll).expect_err("the insertion is still missing");
        files.run(&mut editor, r#"Recover("z/dressing.zonelayer.ron")"#);
        if twice {
            editor.run(Command::SaveAll).expect_err("the zone is still missing");
            drop(editor);
            editor = files.editor();
            editor.keep_journal_at(&journal);
            files.run(&mut editor, r#"Recover("z/square.zone.ron"), Recover("z/dressing.zonelayer.ron"), Recover("z/lights/night.zonelayer.ron")"#);
        }
        assert_eq!(files.disk(), before);
        files.run(&mut editor, "SaveAll");
        assert!(files.layer(&files.night).placements.is_empty());
        assert_eq!(files.zone().placements.len(), usize::from(twice));
        assert_eq!(files.layer(&files.dressing).placements.len(), if twice { 1 } else { 2 });
        assert_eq!(editor.journal().expect("journal").stats().entries, 0);
    }
}

#[test]
fn a_crash_between_writes_keeps_the_saved_offer_until_its_peer_is_recovered() {
    for source in [true, false] {
        let files = Files::new("partially_saved");
        interrupt_layer_move(&files);
        let (saved, first) = if source {
            (
                &files.zone,
                r#"Recover("z/square.zone.ron"),SetProperty(path:"lights[0].intensity",value:"5.0")"#,
            )
        } else {
            (&files.dressing, r#"Recover("z/dressing.zonelayer.ron")"#)
        };
        let journal = sapphire_document::Journal::open(&files.dir.0.join("journal")).expect("journal");
        fs::write(saved, &journal.offer(saved).expect("saved part").entry.text).expect("source");
        journal.close().expect("unlock");
        run_recovery_script(&files, first);
        let (recover, later) = if source {
            (
                r#"Recover("z/square.zone.ron"), Recover("z/dressing.zonelayer.ron")"#,
                r#"SetProperty(path:"instances[0].at[0]",value:"-7.0")"#,
            )
        } else {
            (
                r#"Recover("z/dressing.zonelayer.ron"), Recover("z/square.zone.ron")"#,
                r#"SetProperty(path:"lights[0].intensity",value:"5.0")"#,
            )
        };
        run_recovery_script(&files, &format!("{recover}, {later}"));
        let mut editor = files.editor();
        editor.keep_journal_at(&files.dir.0.join("journal"));
        let offers = editor.journal().expect("journal").offers();
        assert_eq!(offers.len(), 1);
        let remaining = offers[0].entry.path.clone();
        editor.run(Command::Recover(remaining)).expect("last part");
        editor.run(Command::Undo).expect("later edit can be undone");
        editor.run(Command::Undo).expect_err("the other part of the move was already saved");
        editor.run(Command::SaveAll).expect("finish the original move");
        assert!(files.zone().placements.is_empty());
        assert_eq!(files.layer(&files.dressing).placements[1].id, "post");
        assert_eq!(files.zone().lights[0].intensity, 4.0);
        assert_eq!(files.layer(&files.dressing).instances[0].at[0], -6.0);
        drop(editor);
        let journal = sapphire_document::Journal::open(&files.dir.0.join("journal")).expect("journal");
        assert!(journal.offers().is_empty());
    }
}

#[test]
fn script_cleanup_retains_the_destination_of_a_new_move_in_a_recovery() {
    let files = Files::new("recovered_script_move");
    let mut editor = files.editor();
    editor.keep_journal_at(&files.dir.0.join("journal"));
    files.run(&mut editor, r#"SetProperty(path:"lights[0].intensity",value:"7.0")"#);
    drop(editor);
    run_recovery_script(
        &files,
        r#"Recover("z/square.zone.ron"), SelectPlacement(Some("post")),
        MoveToLayer(Some("dressing.zonelayer.ron")),MoveToLayer(Some("lights/night.zonelayer.ron"))"#,
    );
    run_recovery_script(
        &files,
        r#"Recover("z/square.zone.ron"), Recover("z/dressing.zonelayer.ron"), Recover("z/lights/night.zonelayer.ron"), SaveAll"#,
    );
    assert!(files.zone().placements.is_empty());
    assert_eq!(files.zone().lights[0].intensity, 7.0);
    assert_eq!(files.layer(&files.night).placements[0].id, "post");
}

#[test]
fn recovering_a_move_in_either_order_restores_its_bound_undo_and_close() {
    for zone_first in [true, false] {
        let files = Files::new("recover_close");
        interrupt_layer_move(&files);
        let journal = files.dir.0.join("journal");
        let (first, second) =
            if zone_first { (&files.zone, &files.dressing) } else { (&files.dressing, &files.zone) };
        let mut editor = files.editor();
        editor.keep_journal_at(&journal);
        for offer in editor.journal().expect("journal").offers() {
            assert_eq!(offer.entry.version, 5);
            let older = offer.entry.to_text().replacen("version: 5", "version: 2", 1);
            assert!(sapphire_document::JournalEntry::parse(&older).is_err());
        }
        editor.run(Command::Recover(first.clone())).expect("first");
        let before = files.disk();
        for command in [Command::Save, Command::SaveAll, Command::Undo] {
            editor.run(command).expect_err("the move is incomplete");
            assert_eq!(files.disk(), before);
        }
        assert_eq!(editor.journal().expect("journal").offers().len(), 1);
        drop(editor);
        let mut editor = files.editor();
        editor.keep_journal_at(&journal);
        for path in [first, second] {
            editor.run(Command::Recover(path.clone())).expect("recover across sessions");
        }
        files.run(
            &mut editor,
            r#"Open("z/dressing.zonelayer.ron"), Close, CloseWithoutSaving, Open("z/square.zone.ron"), Save"#,
        );
        assert_eq!(files.disk(), before);
        assert!(editor.documents().dirty().is_empty());
    }
}

#[test]
fn recovered_moves_keep_their_position_beneath_later_edits() {
    let files = Files::new("recover_later");
    let journal = files.dir.0.join("journal");
    let mut editor = files.editor();
    editor.keep_journal_at(&journal);
    files.run(
        &mut editor,
        r#"SelectPlacement(Some("post")), MoveToLayer(Some("dressing.zonelayer.ron")),
        SetProperty(path:"lights[0].intensity",value:"9.0")"#,
    );
    drop(editor);
    let mut editor = files.editor();
    editor.keep_journal_at(&journal);
    files.run(&mut editor, r#"Recover("z/square.zone.ron"), Recover("z/dressing.zonelayer.ron"), Open("z/dressing.zonelayer.ron"), Close"#);
    let why = editor.run(Command::CloseWithoutSaving).expect_err("later edit");
    assert!(why.contains("intensity"), "{why}");
    files.run(&mut editor, "SaveAndClose");
    assert!(files.zone().placements.is_empty());
    assert_eq!(files.layer(&files.dressing).placements[1].id, "post");
}

#[test]
fn an_unmatched_move_can_be_discarded_without_taking_other_offers() {
    let files = Files::new("recover_partial");
    interrupt_layer_move(&files);
    let mut editor = files.editor();
    editor.keep_journal_at(&files.dir.0.join("journal"));
    files.run(&mut editor, r#"Recover("z/dressing.zonelayer.ron"), Close, CloseWithoutSaving"#);
    assert!(editor.journal().expect("journal").offer(&files.zone).is_some());
    assert_eq!(files.disk(), [ZONE, DRESSING, NIGHT, COLLIDERS]);
}

#[test]
fn taking_a_file_cannot_split_a_move_and_a_rebase_keeps_it_bound() {
    let files = Files::new("recover_conflict");
    interrupt_layer_move(&files);
    fs::write(&files.dressing, format!("// external\n{DRESSING}")).expect("independent edit");
    let before = files.disk();
    let mut editor = files.editor();
    editor.keep_journal_at(&files.dir.0.join("journal"));
    files.run(&mut editor, r#"Recover("z/square.zone.ron"), Recover("z/dressing.zonelayer.ron")"#);
    let why = editor.run(Command::TakeFile).expect_err("both or neither");
    assert!(why.contains("layer move"), "{why}");
    files.run(&mut editor, r#"MineOnTop, Close, CloseWithoutSaving, Open("z/square.zone.ron"), Save"#);
    assert_eq!(files.disk(), before);
}

#[test]
fn an_already_applied_spelling_does_not_detach_the_next_move_on_rebase() {
    let files = Files::new("move_after_spelling");
    let journal = files.dir.0.join("journal");
    let mut editor = files.editor();
    editor.keep_journal_at(&journal);
    files.run(
        &mut editor,
        r#"SetProperty(path:"lights[0].intensity",value:"4.00"),
        SelectPlacement(Some("post")),MoveToLayer(Some("dressing.zonelayer.ron"))"#,
    );
    drop(editor);
    fs::write(&files.zone, ZONE.replace("intensity: 4.0,", "intensity: 4.00,")).expect("same spelling");
    let before = files.disk();
    let mut editor = files.editor();
    editor.keep_journal_at(&journal);
    files.run(
        &mut editor,
        r#"Recover("z/dressing.zonelayer.ron"), Recover("z/square.zone.ron"),
        MineOnTop, Undo, SaveAll"#,
    );
    assert_eq!(files.disk(), before);
}

#[test]
fn matching_document_ids_cannot_mix_moves_from_different_sessions() {
    let files = Files::new("recover_copies");
    let journal = files.dir.0.join("journal");
    interrupt_layer_move(&files);
    let first = sapphire_document::Journal::open(&journal).expect("first session");
    let zone = first.offer(&files.zone).expect("zone").key.clone();
    let layer = first.offer(&files.dressing).expect("layer").key.clone();
    first.close().expect("leave both offers");
    interrupt_layer_move(&files);
    let mut editor = files.editor();
    editor.keep_journal_at(&journal);
    editor.run(Command::RecoverOffer(zone)).expect("first zone");
    let other = editor
        .journal()
        .expect("journal")
        .offers()
        .iter()
        .find(|offer| offer.entry.id == files.id_of(&files.dressing) && offer.key != layer)
        .expect("second layer")
        .key
        .clone();
    editor.run(Command::RecoverOffer(other)).expect("other layer");
    editor.run(Command::SaveAll).expect_err("neither move is complete");
    assert_eq!(files.disk(), [ZONE, DRESSING, NIGHT, COLLIDERS]);
    assert_eq!(editor.journal().expect("journal").offers().len(), 2);
}

#[test]
fn missing_undo_positions_cannot_split_a_recovered_move() {
    let files = Files::new("recover_over");
    let journal = files.dir.0.join("journal");
    interrupt_layer_move(&files);
    for path in [&files.zone, &files.dressing] {
        fs::write(path, format!("// disk\n{}", fs::read_to_string(path).expect("source"))).expect("conflict");
    }
    let mut editor = files.editor();
    editor.keep_journal_at(&journal);
    files.run(
        &mut editor,
        r#"Recover("z/square.zone.ron"), KeepMine, Recover("z/dressing.zonelayer.ron"), KeepMine"#,
    );
    drop(editor);
    let mut editor = files.editor();
    editor.keep_journal_at(&journal);
    files.run(&mut editor, r#"Recover("z/square.zone.ron"), Recover("z/dressing.zonelayer.ron"), Close"#);
    editor.run(Command::CloseWithoutSaving).expect_err("cannot prove a whole rollback");
    files.run(&mut editor, "SaveAndClose");
    assert!(files.zone().placements.is_empty());
    assert_eq!(files.layer(&files.dressing).placements[1].id, "post");
}

#[test]
fn a_saved_move_part_is_no_longer_required_from_the_journal() {
    let files = Files::new("recover_saved_part");
    let journal = files.dir.0.join("journal");
    let mut editor = files.editor();
    editor.keep_journal_at(&journal);
    files.run(&mut editor, r#"SelectPlacement(Some("post")), MoveToLayer(Some("dressing.zonelayer.ron"))"#);
    // Model a group write where only the destination reached disk before the next journal frame.
    editor.documents_mut().save(files.id_of(&files.dressing)).expect("destination saved");
    editor.run(Command::End).expect("journal frame");
    drop(editor);
    let mut editor = files.editor();
    editor.keep_journal_at(&journal);
    let offers = editor.journal().expect("journal").offers();
    assert_eq!(offers.len(), 1);
    assert_eq!(offers[0].entry.version, 6);
    let older = offers[0].entry.to_text().replacen("version: 6", "version: 5", 1);
    assert!(sapphire_document::JournalEntry::parse(&older).is_err());
    files.run(&mut editor, r#"Recover("z/square.zone.ron"), SaveAll"#);
    assert!(files.zone().placements.is_empty());
    assert_eq!(files.layer(&files.dressing).placements[1].id, "post");
}

#[test]
fn a_hidden_layer_cannot_hide_a_zone_entry_with_the_same_id() {
    let files = Files::new("hidden_duplicate");
    fs::write(&files.dressing, DRESSING.replace("id: \"gate\"", "id: \"post\"")).expect("written");
    let mut editor = files.editor();
    files.run(&mut editor, &pick_at(Vec3::new(6.0, 0.0, 0.0)));
    assert_eq!(selected(&editor), [(files.id_of(&files.dressing), r#"placements["post"]"#.to_owned())]);
    files.run(&mut editor, r#"ShowLayer(layer: "dressing.zonelayer.ron", shown: false)"#);
    let marked = editor.zone_objects().expect("a zone");
    assert_eq!(marked.objects.iter().filter(|object| object.key == "post").count(), 1);
    files.run(&mut editor, &pick_at(Vec3::new(0.0, 3.0, 0.0)));
    assert_eq!(selected(&editor), [(files.id_of(&files.zone), r#"placements["post"]"#.to_owned())]);
}

#[test]
fn a_recorded_duplicate_keeps_supplied_and_generated_ids_across_layers() {
    let files = Files::new("repeat_duplicate");
    let mut editor = files.editor();
    let path = files.dir.0.join(format!("repeat{SCRIPT_SUFFIX}"));
    editor.record_to(path.clone());
    files.run(
        &mut editor,
        r#"SelectObjects([
        (document: "z/square.zone.ron", path: "placements[\"post\"]"),
        (document: "z/dressing.zonelayer.ron", path: "placements[\"gate\"]")
    ]), DuplicateAs(["first"])"#,
    );
    let copies = selected(&editor);
    assert_eq!(copies.len(), 2);
    assert_eq!(copies[0].1, r#"placements["first"]"#);
    let mut replay = files.editor();
    replay.run_script(&Script::read(&path).expect("recorded")).expect("replayed");
    assert_eq!(selected(&replay), copies);
}
