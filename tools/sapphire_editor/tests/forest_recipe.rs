//! The recipe "A plant" and "A forest" of docs/m6-handoff.md walked as a person would (M6 G8, exit test 11): a tree
//! and a grass no one else has, a wood of them on a terrain of its own, the cook, a glade stroked in both, and the
//! cook again. It reads the commands from the document's own `sh` blocks and runs them in the order they stand, on a
//! repository holding what a reader's does before the first one: nothing of the walk's in `content/`, no cook, and no
//! pipeline built. No step is Rust, and it needs no GPU.
//!
//! - **What it holds of the document:** its commands, their order, and the files they name (`walks/ember_wood/`). A
//!   command it doesn't know fails it, so one added or changed is walked or said here to be left, and so does one
//!   gone, left or not. Of the two it leaves, it reads the capture's content, build, zone and tier.
//! - **What it doesn't:** the words, the tables of fields and the refusals quoted under *Wrong*. A person walks those.
//! - **What runs otherwise than as written** ([`Scratch::run`]): the programs are this build's, in place of `cargo
//!   run`'s; the atlases are 64 a side, so CI's cook is quick; the editor looks for no game; the sandbox's capture,
//!   which needs a GPU, and the shipped zones' replays, CI's own job, are left.
//!
//! It needs this tree's pipeline, so it's ignored: CI's Test job runs it once the workspace's tests have built one.
//! By hand: `cargo build -p sapphire_pipeline`, then
//! `cargo test -p sapphire_editor --test forest_recipe -- --ignored`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

use sapphire_assets::AssetId;
use sapphire_editor::cli::{self, Launch};
use sapphire_editor::cook::CookPlan;
use sapphire_editor::cooked::{Cook, sidecar_id};
use sapphire_editor::foliage::CookedFoliage;
use sapphire_render::quality::TierId;
use sapphire_zone::grid::CellCoord;
use sapphire_zone::terrain::TerrainLayers;
use sapphire_zone::{FoliageDocument, ScatterSet};

/// The walk's files, from the repository's root.
const WALK: &str = "tools/sapphire_editor/walks/ember_wood";
/// Where the recipe puts the zone, from the repository's root.
const ZONE: &str = "content/zones/ember_wood";
/// The document, and the headings its two recipes stand between.
const RECIPE: &str = "docs/m6-handoff.md";
const FROM: &str = "### A plant: ";
const TO: &str = "### A zone's look: ";

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).expect("the workspace").to_owned()
}

/// The pipeline built beside this test, as `cargo test --workspace` and `cargo build` leave it.
fn pipeline() -> PathBuf {
    let test = env::current_exe().expect("this test");
    let built = test.parent().and_then(Path::parent).expect("the profile's folder");
    let pipeline = built.join(format!("sapphire_pipeline{}", env::consts::EXE_SUFFIX));
    assert!(pipeline.is_file(), "no pipeline at {}: cargo build -p sapphire_pipeline", pipeline.display());
    pipeline
}

/// The recipes' commands: each line of their `sh` blocks, in order.
fn commands() -> Vec<String> {
    let text = fs::read_to_string(repository().join(RECIPE)).expect("the document");
    let (_, recipes) = text.split_once(FROM).expect("\"A plant\"");
    let (recipes, _) = recipes.split_once(TO).expect("what follows \"A forest\"");
    let mut commands = Vec::new();
    let mut inside = false;
    for line in recipes.lines().map(str::trim) {
        match line {
            "```sh" => inside = true,
            "```" => inside = false,
            command if inside && !command.is_empty() => commands.push(command.to_owned()),
            _ => {}
        }
    }
    commands
}

/// What ran, and printed what: its output, then its errors.
#[track_caller]
fn ran(command: &mut Command) -> (String, String) {
    let ran = command.output().unwrap_or_else(|error| panic!("{command:?}: {error}"));
    let [out, errors] = [&ran.stdout, &ran.stderr].map(|text| String::from_utf8_lossy(text).into_owned());
    assert!(ran.status.success(), "{command:?}: {out}{errors}");
    (out, errors)
}

/// A repository of the walk's own, with nothing in it but the walk's files where they're committed; gone when it ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        // Under the build's own folder, whose path is plain: the temporary folder is a link on macOS, and made
        // canonical it's a `\\?\` path on Windows, where the `..` and `/` of a script's paths aren't read. The editor
        // makes no path canonical that it hands the cooker.
        let dir =
            Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("forest_recipe_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("content/zones")).expect("its content");
        fs::write(dir.join("Cargo.toml"), "").expect("a workspace's mark");
        let walk = repository().join(WALK);
        for folder in ["", "plants", "zone"] {
            copy(&walk.join(folder), &dir.join(WALK).join(folder));
        }
        Self(dir)
    }

    /// Runs one of the recipe's commands from the repository's root: what it printed, or `None` for one left.
    fn run(&self, command: &str) -> Option<(String, String)> {
        let words: Vec<&str> = command.split_whitespace().collect();
        let built = self.0.join(format!("target/tools/sapphire_pipeline{}", env::consts::EXE_SUFFIX));
        match words[..] {
            [
                "cargo",
                "run",
                "-p",
                "sapphire_pipeline",
                "--profile",
                "tools",
                "--locked",
                "--",
                ref rest @ ..,
            ] => {
                let mut command = Command::new(pipeline());
                command.args(rest).args(["--atlas", "64"]);
                Some(ran(command.current_dir(&self.0)))
            }
            [
                "cargo",
                "run",
                "-p",
                "sapphire_editor",
                "--profile",
                "tools",
                "--locked",
                "--",
                ref rest @ ..,
            ] => {
                // Before anything starts: with no script to run, the editor opens a window.
                let arguments: Vec<String> = rest.iter().map(|word| (*word).to_owned()).collect();
                let launch = cli::parse(&arguments);
                assert!(
                    rest.contains(&"--run") && matches!(launch, Ok(Launch::Run(..))),
                    "it would open a window: {command}"
                );
                let mut command = Command::new(env!("CARGO_BIN_EXE_sapphire_editor"));
                command.args(rest).args(["--link", "127.0.0.1:9"]);
                Some(ran(command.current_dir(&self.0)))
            }
            // It builds the pipeline where the editor looks for it, then cooks.
            ["cargo", "xtask", "content", ref rest @ ..] => {
                let cook = match rest {
                    [] => "desktop",
                    ["--cook", cook] => cook,
                    _ => panic!("the recipe cooks as this test can't: {command}"),
                };
                fs::create_dir_all(built.parent().expect("a folder")).expect("its folder");
                fs::copy(pipeline(), &built).expect("the pipeline built");
                Some(self.cook(cook))
            }
            ["cargo", "xtask", "content-check"] => {
                let check = ["content-check", "--source", "content", "--out", "target/content-check"];
                Some(ran(Command::new(&built).args(check).current_dir(&self.0)))
            }
            ["cp", "-R", from, to] => {
                assert!(!self.0.join(to).exists(), "`cp -R` would copy into {to}, not as it");
                copy(&self.0.join(from), &self.0.join(to));
                Some(<(String, String)>::default())
            }
            [content, "cargo", "run", "-p", "sapphire_sandbox", ref rest @ ..] => {
                assert_eq!(content, "SAPPHIRE_CONTENT_DIR=$PWD/target/content/desktop/");
                let of = |flag: &str| rest.iter().skip_while(|word| **word != flag).nth(1).copied();
                assert_eq!(of("--features"), Some("dev"), "`--zone` is a development build's: {command}");
                assert_eq!(of("--zone"), Path::new(ZONE).file_name().and_then(|name| name.to_str()));
                let tier = of("--tier").unwrap_or_default();
                assert!(TierId::from_key(tier).is_some(), "no tier is `{tier}`: {command}");
                assert!(of("--capture").is_some(), "it would open a window: {command}");
                assert!(self.packs("desktop").is_dir(), "its cook came first");
                None
            }
            ["cargo", "xtask", "replay"] => None,
            _ => panic!("the recipe has a command this test doesn't know, to walk or to leave: {command}"),
        }
    }

    /// Cooks as `cargo xtask content --cook <cook>` does, with the pipeline it built.
    fn cook(&self, cook: &str) -> (String, String) {
        let plan = CookPlan::for_cook(&self.packs(cook), None).expect("a plan");
        ran(plan.command().current_dir(&self.0))
    }

    fn packs(&self, cook: &str) -> PathBuf {
        self.0.join("target/content").join(cook)
    }

    /// Each layer's albedo mean, linear, as the last cook took it from the layer's colour map (M6 G4d).
    fn ground_means(&self) -> Vec<[f32; 3]> {
        let path = self.0.join(ZONE).join("ember_wood.terrainlayers.ron");
        let cook = Cook::open(&self.packs("editor")).expect("a cook");
        let bytes = cook.read(sidecar_id(&path).expect("its ID")).expect("it reads").expect("it cooked");
        let table = TerrainLayers::read(&bytes).expect("a layer table");
        table.layers.iter().map(|layer| layer.mean.map(|channel| channel.to_native())).collect()
    }

    /// The wood as the last cook has it.
    fn wood(&self) -> Wood {
        let path = self.0.join(ZONE).join("ember_wood.foliage.ron");
        let document =
            FoliageDocument::from_ron(&fs::read_to_string(&path).expect("there")).expect("it reads");
        let cook = Cook::open(&self.packs("editor")).expect("a cook");
        let cooked = CookedFoliage::find(&cook, sidecar_id(&path).expect("its ID"))
            .expect("it reads")
            .expect("a zone names it");
        let mut wood = Wood::default();
        for &(cell, _) in &cooked.cells {
            let bytes = cooked.read_set(&cook, cell).expect("the cell's set");
            let set = ScatterSet::read(&bytes).expect("it reads");
            for (index, id) in set.ids.iter().enumerate() {
                let [x, _, z] = set.instance(index).position;
                assert!(wood.trees.insert(id.to_native(), [x, z]).is_none(), "an ID is one plant's");
            }
            for clump in cooked.grass(&cook, cell).expect("its terrain is cooked") {
                let [x, _, z] = clump.instance.position;
                assert_eq!(document.kinds[clump.kind as usize].name, "grass");
                assert!(wood.grass.insert(clump.id, [x, z]).is_none(), "an ID is one clump's");
            }
        }
        wood.cells = cooked.cells.iter().map(|(cell, _)| *cell).collect();
        wood
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Copies every file of the folder `from` into `to`, its folders left, as `cp -R` does for one that holds none.
fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("its folder");
    for entry in fs::read_dir(from).unwrap_or_else(|error| panic!("{}: {error}", from.display())) {
        let path = entry.expect("an entry").path();
        if path.is_file() {
            fs::copy(&path, to.join(path.file_name().expect("a name"))).expect("copied");
        }
    }
}

/// What a cook placed: each tree of its sets and each clump its grass places, by stable ID, with where it stands.
#[derive(Debug, Default)]
struct Wood {
    cells: BTreeSet<CellCoord>,
    trees: BTreeMap<u64, [f32; 2]>,
    grass: BTreeMap<u64, [f32; 2]>,
}

/// How far `at` is from the segment `from` to `to`, in metres.
fn from_segment([x, z]: [f32; 2], [x0, z0]: [f32; 2], [x1, z1]: [f32; 2]) -> f32 {
    let [dx, dz] = [x1 - x0, z1 - z0];
    let along = (((x - x0) * dx + (z - z0) * dz) / (dx * dx + dz * dz)).clamp(0.0, 1.0);
    (x - x0 - along * dx).hypot(z - z0 - along * dz)
}

#[test]
#[ignore = "needs this tree's pipeline: cargo build -p sapphire_pipeline"]
fn the_recipes_plant_and_forest_are_documents_and_commands_alone() {
    let scratch = Scratch::new();
    let forest =
        fs::read_to_string(scratch.0.join(WALK).join("zone/ember_wood.foliage.ron")).expect("the forest");
    let (mut plants, mut grown, mut glade, mut checked, mut left) =
        (Vec::new(), None, None, false, Vec::new());
    for command in commands() {
        let Some((printed, said)) = scratch.run(&command) else {
            left.push(command);
            continue;
        };
        if command.contains(" gen-plant ") {
            // Each species' spec makes its sources, and prints the ID the forest's kinds name.
            let [line] = printed.lines().collect::<Vec<_>>()[..] else { panic!("one model: {printed}") };
            let (id, path) = line.split_once(' ').expect("an ID and a path");
            assert_eq!(sidecar_id(&scratch.0.join(path)), Some(AssetId::from_text(id)));
            assert!(forest.contains(id), "the forest's kind names the ID `gen-plant` prints: {id}");
            assert!(!said.contains("warning"), "{said}");
            plants.push(path.rsplit(['/', '\\']).next().expect("a file").to_owned());
        } else if command.contains("/grow.commands.ron") {
            let wood = scratch.wood();
            holds_a_wood(&wood);
            // The ring's edge fades toward each layer's colour map's mean, the cook's (M6 G4d): the turf's green, the
            // soil's brown, never white for a table that names no mean.
            let [turf, soil] = scratch.ground_means()[..] else { panic!("two layers") };
            assert!(
                turf[1] > turf[0] && turf[1] > turf[2] && turf[1] < 0.5,
                "the turf's mean is green: {turf:?}"
            );
            assert!(soil[0] > soil[2] && soil[0] < 0.5, "the soil's mean is brown: {soil:?}");
            grown = Some(wood);
        } else if command.contains("/stroke.commands.ron") {
            let wood = scratch.wood();
            holds_a_glade(grown.as_ref().expect("grown first"), &wood);
            glade = Some(wood);
        } else if command.contains("content-check") {
            assert!(
                glade.is_some() && format!("{printed}{said}").contains(" 0 problem(s)"),
                "{printed}{said}"
            );
            checked = true;
        }
    }
    assert_eq!(plants, ["ember_birch_young.glb", "ember_grass_clump.glb"], "both plants are the recipe's");
    assert!(glade.is_some(), "the recipe grows the wood and strokes it");
    assert!(checked, "the recipe checks the content");
    let [capture, replay] = &left[..] else {
        panic!("the recipe captures the wood and replays, once each: {left:?}")
    };
    assert!(capture.contains("sapphire_sandbox") && replay == "cargo xtask replay", "{left:?}");

    // Cooked again with nothing changed, nothing is cooked.
    let (_, said) = scratch.cook("editor");
    assert!(said.contains(" 0 cooked, "), "the second cook is free: {said}");
}

/// What the grow script and its cook leave: a wood and its meadow, over the terrain's four cells alone.
fn holds_a_wood(grown: &Wood) {
    let cells = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(x, z)| CellCoord { x, z });
    assert_eq!(grown.cells, BTreeSet::from(cells), "a set or grass a cell of its terrain");
    assert!(grown.trees.len() > 20, "a wood of {} birches", grown.trees.len());
    assert!(grown.grass.len() > 4_000, "a meadow of {} clumps", grown.grass.len());
    for &[x, z] in grown.trees.values() {
        assert!((4.0..=60.0).contains(&x) && (4.0..=60.0).contains(&z), "in the wood: ({x}, {z})");
        assert!((x - 48.0).hypot(z - 16.0) >= 4.0, "off the rock: ({x}, {z})");
    }
}

/// What the stroke script and its cook leave of `grown`: a glade in the trees and the grass, and all else as it was.
fn holds_a_glade(grown: &Wood, glade: &Wood) {
    // The glade: its birches and its grass go, and nothing else moves, by stable ID.
    let gone = |was: &BTreeMap<u64, [f32; 2]>, now: &BTreeMap<u64, [f32; 2]>| -> Vec<[f32; 2]> {
        assert!(now.iter().all(|(id, at)| was.get(id) == Some(at)), "what stays stands where it stood");
        was.iter().filter(|(id, _)| !now.contains_key(id)).map(|(_, at)| *at).collect()
    };
    let felled = gone(&grown.trees, &glade.trees);
    assert!(!felled.is_empty() && !glade.trees.is_empty(), "{} felled", felled.len());
    let by_birch = |at: &[f32; 2]| from_segment(*at, [14.0, 18.0], [26.0, 18.0]);
    // A stroke's samples are a metre or less apart, so its edge is within one of its radius.
    assert!(felled.iter().all(|at| by_birch(at) < 8.0), "within the stroke: {felled:?}");
    assert!(glade.trees.values().all(|at| by_birch(at) > 6.0), "none left well inside it");
    let was: BTreeSet<u64> = grown.grass.keys().copied().collect();
    let now: BTreeSet<u64> = glade.grass.keys().copied().collect();
    let by_grass = |at: &[f32; 2]| from_segment(*at, [16.0, 18.0], [24.0, 18.0]);
    assert!(glade.grass.values().all(|at| by_grass(at) > 3.0), "no grass left well inside it");
    assert!(was.difference(&now).count() > 100, "a glade of grass went");
    for id in was.difference(&now) {
        assert!(by_grass(&grown.grass[id]) < 5.0, "grass goes in the stroke alone");
    }
    // Grass keeps off a trunk, so it comes back where a birch went, and nowhere else.
    for id in now.difference(&was) {
        let [x, z] = glade.grass[id];
        let trunk = felled.iter().map(|[tx, tz]| (x - tx).hypot(z - tz)).fold(f32::INFINITY, f32::min);
        assert!(trunk < 1.0, "new grass where a birch stood: ({x}, {z})");
    }
}
