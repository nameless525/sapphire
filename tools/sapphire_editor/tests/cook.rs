//! Cooking from the editor (M6 T5) with the real pipeline: a save cooks, a refused material shows its refusal on
//! its field, and the editor's cook writes the bytes `cargo xtask content` does.
//!
//! They run the pipeline `cargo xtask content` builds (`target/tools/sapphire_pipeline`), which must be this tree's,
//! so they're ignored: `cargo xtask content --cook editor`, then
//! `cargo test -p sapphire_editor --test cook -- --ignored --test-threads=1`. The editor's own counts and timing
//! of cooks are `sapphire_editor::cook`'s unit tests, with no process.

use std::fs;
use std::path::{Path, PathBuf};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use sapphire_editor::commands::{SCRIPT_SUFFIX, Script};
use sapphire_editor::cook::{CookPlan, Cooker, Pipeline};
use sapphire_editor::shell::Pane;
use sapphire_editor::{Editor, Options};

const SWATCH: &str = include_str!("../../../content/samples/swatch_bands.material.ron");
const SWATCH_META: &str = include_str!("../../../content/samples/swatch_bands.material.ron.meta");

/// An ID no source has.
const NOWHERE: &str = "5e1f0c2a-6b7d-4f1e-9a3c-2d8e4b6f0a17";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).expect("the workspace").to_owned()
}

/// The pipeline `cargo xtask content` builds.
fn pipeline() -> PathBuf {
    root().join(format!("target/tools/sapphire_pipeline{}", std::env::consts::EXE_SUFFIX))
}

/// A folder of the test's own, laid out as a repository is: `content/` and `target/content/editor/`.
struct Tree(PathBuf);

impl Tree {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("sapphire_editor_cook_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("content")).expect("its content");
        fs::create_dir_all(dir.join("target/content/editor")).expect("its cook");
        Self(dir)
    }

    fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().expect("a parent")).expect("its folder");
        fs::write(&path, text).expect("written");
        path
    }

    fn packs(&self) -> PathBuf {
        self.0.join("target/content/editor")
    }

    /// Runs `commands` as a script file beside the content, as `--run` does, and what they asked to cook.
    fn run(&self, editor: &mut Editor, commands: &str) {
        let path =
            self.write(&format!("steps{SCRIPT_SUFFIX}"), &format!("(version: 1, commands: [{commands}])"));
        let script = Script::read(&path).unwrap_or_else(|error| panic!("{error}"));
        editor.run_script(&script).unwrap_or_else(|error| panic!("{error}"));
        editor.finish_cooks();
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
#[ignore = "needs this tree's pipeline: cargo xtask content"]
fn the_zone_pack_on_disk_includes_the_windows_last_save() {
    use sapphire_editor::commands::Command;

    let tree = Tree::new("save_quit");
    let path = tree.write(
        "content/hills.zone.ron",
        r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 4.0)))"#,
    );
    tree.write("content/hills.zone.ron.meta",
        &format!(r#"(type: "sapphire::assets::AssetMeta", version: 1, data: (id: "{GAP_ZONE_ID}", importer: Zone(())))"#));
    for size in [8, 16] {
        let mut editor = Editor::new(Options {
            file: Some(path.clone()),
            content: Some(tree.packs()),
            pipeline: Some(pipeline()),
            ..Options::default()
        });
        editor
            .run(Command::SetProperty { path: "grid.cell_size".into(), value: format!("{size}.0") })
            .expect("edit");
        if size == 8 {
            editor.run(Command::Save).expect("save");
            editor.run(Command::Quit).expect("quit");
        } else {
            editor.run(Command::Quit).expect("quit");
            editor.run(Command::SaveAndQuit).expect("save and quit");
        }
        assert!(editor.may_quit());
        drop(editor);
        let cook = sapphire_editor::cooked::Cook::open(&tree.packs()).expect("a cook");
        let bytes = cook.read(GAP_ZONE_ID.parse().expect("ID")).expect("read").expect("zone");
        let zone = sapphire_zone::Zone::read(&bytes).expect("valid zone");
        assert_eq!(zone.presentation.grid().cell_size, size as f32);
    }
}

/// A material bound to a texture no source has saves, its cook is refused, and the editor names the document and
/// the field: on the top bar, at the top of Properties and on the field's own row. Taking the binding back cooks
/// clean, and the refusal goes.
#[test]
#[ignore = "needs this tree's pipeline: cargo xtask content"]
fn a_broken_material_shows_its_refusal_by_field() {
    let tree = Tree::new("material");
    let material = tree.write("content/broken/swatch.material.ron", SWATCH);
    tree.write("content/broken/swatch.material.ron.meta", SWATCH_META);
    let mut editor = Editor::new(Options {
        file: Some(material.clone()),
        content: Some(tree.packs()),
        link: Some("127.0.0.1:9".parse().expect("an address")),
        pipeline: Some(pipeline()),
        game: None,
    });
    tree.run(
        &mut editor,
        &format!(r#"SetProperty(path: "base_color_map", value: "Some(\"{NOWHERE}\")"), Save"#),
    );
    let refusal = editor.cook_refusal().expect("the cook refused it").clone();
    assert_eq!(refusal.field.as_deref(), Some("base_color_map"), "{refusal:?}");
    let source = refusal.source.as_deref().expect("a source").canonicalize().expect("there");
    assert_eq!(source, material.canonicalize().expect("there"));
    assert!(refusal.message.contains("texture slot `base_color`"), "{}", refusal.message);
    let stats = editor.cook_stats().expect("a cook ran");
    assert_eq!((stats.cooks, stats.cooks_failed), (1, 1));
    assert_eq!(editor.cooks_landed(), 0);

    editor.shell_mut().open(Pane::Properties);
    let mut harness = Harness::builder()
        .with_size((1400.0, 900.0))
        .with_accessibility_check(false)
        .build_ui_state(|ui, editor: &mut Editor| editor.ui(ui), editor);
    harness.run_steps(4);
    assert!(harness.query_by_label_contains("cook refused swatch.material.ron at base_color_map").is_some());
    assert!(harness.query_by_label_contains("The cook refused this at base_color_map").is_some());
    assert!(harness.query_by_label_contains("(refused)").is_some(), "the field's own row");
    let mut editor = harness.into_state();

    tree.run(&mut editor, r#"SetProperty(path: "base_color_map", value: "None"), Save"#);
    assert_eq!(editor.cook_refusal(), None, "{:?}", editor.cook_refusal());
    let stats = editor.cook_stats().expect("cooks ran");
    assert_eq!((stats.cooks, stats.cooks_failed), (2, 1));
    assert_eq!(editor.cooks_landed(), 1);
    assert!(tree.packs().join("shared.spack").is_file(), "the clean cook packed");
}

/// M6 T16a: the sequencer's keys through the real cook. A face key added by its preset name cooks clean; a subtitle
/// added with a Fluent key the string tables don't hold is refused by the cook on its field, and one they hold cooks
/// clean again.
#[test]
#[ignore = "needs this tree's pipeline: cargo xtask content"]
fn the_sequencers_keys_cook_by_preset_and_by_the_tables_keys() {
    let tree = Tree::new("sequencer_keys");
    let content = root().join("content");
    let copy = |from: &str, to: &str| {
        tree.write(to, &fs::read_to_string(content.join(from)).expect("a shipped source"));
    };
    for file in ["court_gate.timeline.ron", "court_gate.timeline.ron.meta"] {
        copy(&format!("zones/lantern_ward/{file}"), &format!("content/gate/{file}"));
    }
    for file in ["en.locale.ron", "en.locale.ron.meta", "en/cutscenes.ftl", "en/cutscenes.ftl.meta"] {
        copy(&format!("loc/{file}"), &format!("content/loc/{file}"));
    }
    let gate = tree.0.join("content/gate/court_gate.timeline.ron");
    let mut editor = Editor::new(Options {
        file: Some(gate.clone()),
        content: Some(tree.packs()),
        link: Some("127.0.0.1:9".parse().expect("an address")),
        pipeline: Some(pipeline()),
        game: None,
    });
    tree.run(&mut editor, r#"Scrub(60), AddKey(lane: Faces("hero"), name: Some("surprised"), at: 60), Save"#);
    assert_eq!(editor.cook_refusal(), None, "{:?}", editor.cook_refusal());
    assert_eq!(editor.cooks_landed(), 1, "the face cooked clean");

    tree.run(
        &mut editor,
        r#"Scrub(500), AddKey(lane: Subtitles, name: Some("subtitle-court-gate-unwritten"), at: 500), Save"#,
    );
    let refusal = editor.cook_refusal().expect("the cook refused it").clone();
    assert_eq!(refusal.field.as_deref(), Some("subtitles[3].key"), "{refusal:?}");
    let source = refusal.source.as_deref().expect("a source").canonicalize().expect("there");
    assert_eq!(source, gate.canonicalize().expect("there"));
    assert!(refusal.message.contains("locale `en`"), "{}", refusal.message);

    tree.run(
        &mut editor,
        r#"SetProperty(path: "subtitles[3].key", value: "\"subtitle-court-gate-answer\""), Save"#,
    );
    assert_eq!(editor.cook_refusal(), None, "{:?}", editor.cook_refusal());
    assert_eq!(editor.cooks_landed(), 2);
}

/// Every file the editor's cook of `content/` writes is the bytes `cargo xtask content --cook editor` wrote: the same
/// pipeline with the same arguments, into packs of its own.
#[test]
#[ignore = "needs this tree's pipeline and its editor cook: cargo xtask content --cook editor"]
#[allow(clippy::print_stdout, reason = "the count is for a person reading --nocapture")]
fn a_cook_from_the_editor_is_cargo_xtask_contents() {
    let shipped = root().join("target/content/editor");
    let mut plan = CookPlan::for_cook(&shipped, None).expect("the repository's editor cook");
    let tree = Tree::new("same_bytes");
    plan.packs = tree.packs();
    plan.loose = tree.0.join("target/content/loose/editor");
    let mut cooker = Cooker::new(Box::new(Pipeline::new(plan)));
    cooker.ask(0.0);
    let cooked = cooker.settle().expect("a cook ran");
    assert!(cooked.is_ok(), "{cooked:?}");
    let ours = files(&tree.packs());
    let theirs = files(&shipped);
    assert_eq!(
        ours.iter().map(|(path, _)| path).collect::<Vec<_>>(),
        theirs.iter().map(|(path, _)| path).collect::<Vec<_>>(),
        "the same files"
    );
    for ((path, ours), (_, theirs)) in ours.iter().zip(&theirs) {
        assert!(ours == theirs, "{} differs", path.display());
    }
    println!("{} files, the same bytes", ours.len());
}

/// Every file under `dir`, by its path there, with its bytes.
fn files(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    let mut folders = vec![dir.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).expect("a folder") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let bytes = fs::read(&path).expect("a file");
                found.push((path.strip_prefix(dir).expect("under it").to_owned(), bytes));
            }
        }
    }
    found.sort();
    found
}

/// Two floors 40 m apart with nothing between them: what's at x 20 is off the navmesh (M6 T11).
const TWO_FLOORS: &str = r#"(type: "sapphire::colliders::ColliderDocument", version: 1, data: (colliders: [
    (name: "west", shape: Box(half_extents: (10.0, 0.5, 10.0)), position: (0.0, -0.5, 0.0)),
    (name: "east", shape: Box(half_extents: (10.0, 0.5, 10.0)), position: (40.0, -0.5, 0.0)),
]))"#;
const TWO_FLOORS_ID: &str = "0aec06e8-ef8a-4f60-8dce-1e159cc277fa";
const GAP_ZONE_ID: &str = "7c1e2f3a-4b5d-4e6f-8a9b-0c1d2e3f4a5b";

/// A zone on [`TWO_FLOORS`] with a navmesh over both: three spawners on the west floor, the first walking a patrol
/// there, and a checkpoint on each floor.
fn gap_zone() -> String {
    format!(
        r#"(type: "sapphire::zone::ZoneDocument", version: 2, data: (
    grid: (cell_size: 32.0),
    colliders: Some("{TWO_FLOORS_ID}"),
    navigation: Some((min: (-16.0, -16.0), max: (56.0, 16.0))),
    spawners: [
        (name: "west", position: (0.0, 0.0, 0.0), spawns: "warrior", patrol: "walk"),
        (name: "lost", position: (0.0, 0.0, 4.0), spawns: "warrior"),
        (name: "far", position: (0.0, 0.0, -4.0), spawns: "warrior"),
    ],
    checkpoints: [
        (name: "gate", position: (2.0, 0.0, 6.0), yaw_degrees: 0.0, volume: Sphere(radius: 1.0)),
        (name: "east", position: (40.0, 0.0, 0.0), yaw_degrees: 0.0, volume: Sphere(radius: 1.0)),
    ],
    splines: [(name: "walk", points: [(0.0, 0.0, 0.0), (5.0, 0.0, 5.0)])],
))"#
    )
}

/// The polygons of the navmesh the cook in `packs` has for the zone `zone`, read as the runtime reads them, or why
/// not: no cook, none for the zone, or a zone or navmesh of an older layout.
fn cooked_polygons(packs: &Path, zone: sapphire_assets::AssetId) -> Result<usize, String> {
    let cook = sapphire_editor::cooked::Cook::open(packs)?;
    let cooked = cook.read(zone)?.ok_or("the cook has no such zone")?;
    sapphire_zone::Zone::read(&cooked).map_err(|error| format!("the cooked zone doesn't read: {error}"))?;
    let bytes = cook.read(zone.sub_asset("navigation"))?.ok_or("the cook has no navmesh for it")?;
    let mesh = sapphire_navmesh::NavMesh::read(&bytes)
        .map_err(|error| format!("its navmesh doesn't read: {error}"))?;
    Ok(sapphire_nav::NavGraph::new(mesh).polygon_count())
}

/// Debug draw is one switch and one set of rings a process: a test here that draws and collects holds this.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// What the viewport would draw of `editor`'s current zone's overlay this frame, with its marks: what it counts.
fn draw_overlay(editor: &mut Editor) -> (sapphire_editor::overlay::OverlayDrawn, u32) {
    use sapphire_core::debug_draw as dd;
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let overlay = editor.zone_overlay().expect("a zone");
    let objects = editor.zone_objects().expect("a zone");
    let marks = sapphire_editor::viewport::ZoneMarks { objects, selected: Vec::new() };
    dd::set_enabled(true);
    let (mut collector, mut list) = (dd::Collector::new(), dd::DebugDrawList::default());
    collector.collect(0.0, &mut list);
    let drawn = sapphire_editor::viewport::draw_zone(Some(&marks), None, None, &overlay, None);
    collector.collect(0.0, &mut list);
    dd::set_enabled(false);
    (drawn, list.stats.dropped)
}

/// The row's own (M6 T11), through the real cook: a spawner dragged off the navmesh is marked after the one cook its
/// save makes, with the cook's message, and dragged back the next cook clears it; the same for a checkpoint and a
/// patrol point; and two spawners and a patrol point off at once are all marked after one cook. The navmesh drawn
/// counts the `.snav`'s polygons, and stays drawn, said to be stale, while the cook is refused.
#[test]
#[ignore = "needs this tree's pipeline: cargo xtask content"]
fn points_dragged_off_the_navmesh_are_marked_after_one_cook_until_dragged_back() {
    let tree = Tree::new("navigation_refusals");
    let zone = tree.write("content/gap/gap.zone.ron", &gap_zone());
    tree.write(
        "content/gap/gap.zone.ron.meta",
        &format!(r#"(type: "sapphire::assets::AssetMeta", version: 1, data: (id: "{GAP_ZONE_ID}", importer: Zone(())))"#),
    );
    tree.write("content/gap/gap.colliders.ron", TWO_FLOORS);
    tree.write(
        "content/gap/gap.colliders.ron.meta",
        &format!(
            r#"(type: "sapphire::assets::AssetMeta", version: 1, data: (id: "{TWO_FLOORS_ID}", importer: Colliders(())))"#
        ),
    );
    let mut editor = Editor::new(Options {
        file: Some(zone.clone()),
        content: Some(tree.packs()),
        link: Some("127.0.0.1:9".parse().expect("an address")),
        pipeline: Some(pipeline()),
        game: None,
    });
    let zone_id: sapphire_assets::AssetId = GAP_ZONE_ID.parse().expect("an ID");
    tree.run(&mut editor, "ShowNavigation(true), ShowRefusals(true), Save");
    assert_eq!(editor.cook_refusal(), None, "{:?}", editor.cook_refusal());
    editor.poll(1.0);
    let polygons =
        cooked_polygons(&tree.packs(), zone_id).unwrap_or_else(|why| panic!("the cook's navmesh: {why}"));
    let outline = editor.zone_overlay().expect("a zone").navigation.expect("drawn");
    assert_eq!(outline.polygon_count(), polygons, "the .snav's polygons");
    let (drawn, dropped) = draw_overlay(&mut editor);
    assert_eq!((drawn.polygons, drawn.polygons_dropped, dropped), (polygons, 0, 0), "{drawn:?}");

    let marked = |editor: &mut Editor| -> Vec<(String, [f32; 3])> {
        let overlay = editor.zone_overlay().expect("a zone");
        for mark in overlay.refused.iter() {
            assert!(mark.message.contains("isn't on the navmesh"), "the cook's message: {}", mark.message);
        }
        overlay
            .refused
            .iter()
            .map(|mark| (mark.field.clone().unwrap_or_default(), mark.place.to_array()))
            .collect()
    };
    let cooks = |editor: &Editor| editor.cook_stats().expect("cooks ran").cooks;
    for (path, off, back, field, place) in [
        (r#"spawners[\"lost\"].position[0]"#, "20.0", "0.0", "spawners[1]", [20.0, 0.0, 4.0]),
        (r#"checkpoints[\"gate\"].position[0]"#, "20.0", "2.0", "checkpoints[0]", [20.0, 0.0, 6.0]),
        (r#"splines[\"walk\"].points[1][0]"#, "20.0", "5.0", "splines[0].points[1]", [20.0, 0.0, 5.0]),
    ] {
        let before = cooks(&editor);
        tree.run(&mut editor, &format!(r#"SetProperty(path: "{path}", value: "{off}"), Save"#));
        assert_eq!(cooks(&editor), before + 1, "one cook");
        assert_eq!(marked(&mut editor), [(field.to_owned(), place)], "{field} off");
        let rows: Vec<Option<&str>> =
            editor.content_problems().iter().map(|problem| problem.at.field()).collect();
        assert_eq!(rows, [Some(field)], "its problem's row");
        // The refused cook wrote no packs: the last good navmesh is still drawn.
        editor.poll(2.0);
        assert!(editor.zone_overlay().expect("a zone").navigation.is_some(), "stale, still drawn");
        tree.run(&mut editor, &format!(r#"SetProperty(path: "{path}", value: "{back}"), Save"#));
        assert_eq!(editor.cook_refusal(), None, "{field} back: {:?}", editor.cook_refusal());
        assert!(marked(&mut editor).is_empty(), "{field} cleared");
    }

    let before = cooks(&editor);
    tree.run(
        &mut editor,
        r#"SetProperty(path: "spawners[\"lost\"].position[0]", value: "20.0"), SetProperty(path: "spawners[\"far\"].position[0]", value: "21.0"), SetProperty(path: "splines[\"walk\"].points[1][0]", value: "22.0"), Save"#,
    );
    assert_eq!(cooks(&editor), before + 1, "one cook");
    assert_eq!(
        marked(&mut editor),
        [
            ("spawners[1]".to_owned(), [20.0, 0.0, 4.0]),
            ("spawners[2]".to_owned(), [21.0, 0.0, -4.0]),
            ("splines[0].points[1]".to_owned(), [22.0, 0.0, 5.0]),
        ],
        "all three after one cook"
    );
    assert_eq!(editor.content_problems().len(), 3, "{:?}", editor.content_problems());
}

/// Each shipped zone's navmesh (M6 T11), from this tree's editor cook, draws every polygon of its `.snav` in the
/// room debug draw leaves a thread after the zone's own marks: none dropped. Skipped, saying so, without the cook
/// or with one older than this tree.
#[test]
#[ignore = "needs this tree's editor cook: cargo xtask content --cook editor"]
#[allow(clippy::print_stdout, reason = "the counts are for a person reading --nocapture")]
fn every_shipped_zones_navmesh_draws_whole() {
    let packs = root().join("target/content/editor");
    for zone in ["lantern_ward/lantern_ward", "proving_ground/proving_ground", "proving_hub/proving_hub"] {
        let path = root().join(format!("content/zones/{zone}.zone.ron"));
        let id = sapphire_editor::cooked::sidecar_id(&path).expect("a shipped zone has its sidecar");
        let polygons = match cooked_polygons(&packs, id) {
            Ok(polygons) => polygons,
            Err(why) => {
                println!(
                    "skipped: no editor cook of {zone} that reads ({why}); `cargo xtask content --cook editor`"
                );
                return;
            }
        };
        let mut editor = Editor::new(Options {
            file: Some(path),
            content: Some(packs.clone()),
            link: Some("127.0.0.1:9".parse().expect("an address")),
            pipeline: None,
            game: None,
        });
        editor.run(sapphire_editor::commands::Command::ShowNavigation(true)).expect("runs");
        editor.poll(1.0);
        // The cook's zone and navmesh read above, so an editor that draws none is what this test is for.
        let outline = (editor.zone_overlay().expect("a zone").navigation).unwrap_or_else(|| {
            panic!("{zone}: the editor drew no navmesh: {:?}", editor.navigation_trouble())
        });
        let marks = editor.zone_objects().expect("a zone").shapes();
        let (drawn, dropped) = draw_overlay(&mut editor);
        println!(
            "{zone}: {polygons} polygons, {} lines, {} ground, after {marks} marks, of {} calls",
            outline.lines(),
            outline.ground_polygons(),
            sapphire_core::debug_draw::THREAD_BUFFER
        );
        assert_eq!(outline.polygon_count(), polygons, "{zone}: the .snav's");
        assert_eq!((drawn.polygons, drawn.polygons_dropped, dropped), (polygons, 0, 0), "{zone}: {drawn:?}");
    }
}
