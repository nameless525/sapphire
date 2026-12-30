//! Grass in the foliage pane (M6 G8), headless, on the tests' grove on a small terrain ([`foliage_cook`]): the
//! plan's grass is what a zone's ring places over the cell, clump for clump by stable ID; a stroke of a grass kind
//! writes the terrain's cover, so the grass there goes or comes and nothing else moves, through undo, redo, a save
//! and its cook; and what can't be stroked is refused by its words. The pane's own kittest and its script twin are
//! `panes.rs`' and `scripts.rs`'; the cell in 3D is `viewport_stage.rs`'.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::{env, fs};

use sapphire_assets::AssetId;
use sapphire_editor::commands::{Command, SCRIPT_SUFFIX, Script};
use sapphire_editor::cooked::Cook;
use sapphire_editor::foliage::{CookedFoliage, GRASS_SHARE, StrokedInto, cover_layer, plan, stroked_into};
use sapphire_editor::{Editor, capture};
use sapphire_zone::foliage::{
    CHUNK_SIZE, GroundPoint, Placed, ScatterInstance, Surroundings, place_grass_chunk,
};
use sapphire_zone::grid::CellCoord;
use sapphire_zone::{FoliageDocument, ScatterSet};

mod foliage_cook;

use foliage_cook::{FOLIAGE_ID, GRID, GROVE, Grove, StandIn, editor as on_the_grove};

/// A folder of the test's own, gone when it ends.
struct TestDir(PathBuf);

impl TestDir {
    fn new(name: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = env::temp_dir().join(format!("sapphire_grass_{name}_{}_{unique}", std::process::id()));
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

#[track_caller]
fn run(editor: &mut Editor, dir: &TestDir, commands: &str) {
    let path = dir.0.join(format!("grass{SCRIPT_SUFFIX}"));
    fs::write(&path, format!("(version: 1, commands: [{commands}])")).expect("a script");
    let script = Script::read(&path).unwrap_or_else(|error| panic!("{error}"));
    editor.run_script(&script).unwrap_or_else(|error| panic!("{error}"));
}

#[track_caller]
fn refused(editor: &mut Editor, command: &str) -> String {
    editor.run(Command::parse(command).unwrap_or_else(|error| panic!("{error}"))).expect_err("refused")
}

fn find(grove: &Grove) -> (Cook, CookedFoliage) {
    let cook = Cook::open(&grove.cook).expect("a cook");
    let found = CookedFoliage::find(&cook, AssetId::from_text(FOLIAGE_ID)).expect("it reads");
    (cook, found.expect("a zone names it"))
}

/// Every clump of the grove's cook, cell after cell, by its stable ID.
fn grown(grove: &Grove) -> BTreeMap<u64, Placed> {
    let (cook, cooked) = find(grove);
    let mut grown = BTreeMap::new();
    for (cell, _) in &cooked.cells {
        for clump in cooked.grass(&cook, *cell).expect("its grass") {
            assert_eq!(GRID.cell_of(clump.instance.position), *cell, "its own cell's");
            assert!(grown.insert(clump.id, clump).is_none(), "an ID is one clump's");
        }
    }
    grown
}

/// The terrain's tiles as the editor holds them, or their files where it has none open, by cell.
fn tiles(editor: &Editor, grove: &Grove) -> BTreeMap<CellCoord, Vec<u8>> {
    let held = |cell: CellCoord| {
        let open = editor.documents().binary(Grove::tile_id(cell));
        open.map_or_else(|| grove.tile(cell).to_bytes(), |tile| tile.bytes().to_vec())
    };
    Grove::land().map(|cell| (cell, held(cell))).collect()
}

/// How far `at` is from the segment `from` to `to` along X, in metres.
fn from_stroke([x, _, z]: [f32; 3], from: f32, to: f32, along: f32) -> f32 {
    (x - x.clamp(from, to)).hypot(z - along)
}

/// The plan's grass is the ring's: what `place_grass_chunk` places over each chunk of the zone on the tiles' own
/// cover, off the oaks, the same clumps by ID at the same places, in each cell; and the pane draws one in
/// [`GRASS_SHARE`] of them, by ID.
#[test]
fn the_plans_grass_is_the_rings_clump_for_clump() {
    let dir = TestDir::new("plan");
    let grove = Grove::on_terrain(&dir.0);
    let sets = grove.cook();
    let document = FoliageDocument::from_ron(GROVE).expect("it reads");
    let ground = |_: f32, _: f32| Some(GroundPoint { height: 0.0, normal: [0.0, 1.0, 0.0] });
    let files: BTreeMap<CellCoord, _> = Grove::land().map(|cell| (cell, grove.tile(cell))).collect();
    let cover = |x: f32, z: f32| {
        let cell = GRID.cell_of([x, 0.0, z]);
        let local = |at: f32, cell: i32| ((at - cell as f32 * 32.0).round() as usize).min(32);
        Some(files.get(&cell)?.cover[local(z, cell.z) * 33 + local(x, cell.x)])
    };
    let mut near = Vec::new();
    for bytes in sets.values() {
        let set = ScatterSet::read(bytes).expect("a set");
        for run in set.runs.iter() {
            let first = run.first_chunk.to_native() as usize;
            for chunk in &set.chunks[first..first + run.chunk_count.to_native() as usize] {
                let start = chunk.first.to_native() as usize;
                near.extend((start..start + chunk.count.to_native() as usize).map(|index| Placed {
                    kind: run.kind.to_native(),
                    id: 0,
                    instance: set.instance(index),
                }));
            }
        }
    }
    let mut ring: BTreeMap<u64, (u32, ScatterInstance)> = BTreeMap::new();
    let span = (64.0 / CHUNK_SIZE) as i32;
    let mut out = Vec::new();
    for chunk in (-span..span).flat_map(|z| (-span..span).map(move |x| [x, z])) {
        place_grass_chunk(&document, &ground, &cover, &Surroundings::default(), chunk, 1.0, &near, &mut out);
        ring.extend(out.iter().map(|clump| (clump.id, (clump.kind, clump.instance))));
    }
    let plans = grown(&grove);
    assert!(ring.len() > 500, "{} clumps", ring.len());
    assert_eq!(plans.len(), ring.len());
    for (id, clump) in &plans {
        assert_eq!(ring.get(id), Some(&(clump.kind, clump.instance)), "{id:016x}");
    }

    // The pane's plan of a cell: its set and one clump in eight.
    let mut editor = on_the_grove(&grove);
    run(&mut editor, &dir, "OpenPane(Foliage), FoliageCell(Some((-1, -1)))");
    let ctx = egui::Context::default();
    for pass in 0..2 {
        let input = capture::raw_input(1400, 900, f64::from(pass) * 0.1);
        ctx.run_ui(input, |ui| editor.ui(ui)).textures_delta.clear();
    }
    let (shown, cell, _) = editor.foliage_plan().unwrap_or_else(|| panic!("{:?}", editor.foliage_trouble()));
    let (cook, cooked) = find(&grove);
    let clumps = cooked.grass(&cook, cell).expect("its grass");
    let bytes = cooked.read_set(&cook, cell).expect("its set");
    let set = ScatterSet::read(&bytes).expect("it reads");
    assert!(shown == &plan(set, &clumps, &document, GRID, cell, shown.size), "the pane's plan");
    let drawn: Vec<Placed> = clumps.iter().copied().filter(|clump| clump.id % GRASS_SHARE == 0).collect();
    assert!(drawn.len() * 4 < clumps.len() && !drawn.is_empty(), "{} of {}", drawn.len(), clumps.len());
    assert!(shown == &plan(set, &drawn, &document, GRID, cell, shown.size), "one in eight, by ID");
    assert!(shown != &plan(set, &[], &document, GRID, cell, shown.size), "and it shows");
}

/// A stroke of grass is the terrain's cover alone: one step across its tiles, which undo and redo take whole and
/// the foliage document has no part in. Saved and cooked, the grass within it is gone and every other clump and
/// plant stands as it stood; a stroke at a density brings grass where the ground was bare.
#[test]
fn a_grass_stroke_moves_the_grass_there_and_nowhere_else() {
    let dir = TestDir::new("stroke");
    let grove = Grove::on_terrain(&dir.0);
    let sets = grove.cook();
    let before = grown(&grove);
    let mut editor = on_the_grove(&grove);
    editor.cook_with(Box::new(StandIn(grove.clone())));
    let start = tiles(&editor, &grove);
    // Across the cells' shared edge at x = -32.
    let clear =
        r#"FoliageStroke(kind: "clump", from: (-36.0, -20.0), to: (-12.0, -20.0), radius: 5.0, density: 0)"#;
    run(&mut editor, &dir, clear);
    let cleared = tiles(&editor, &grove);
    let changed: Vec<[i32; 2]> = start
        .iter()
        .filter(|(cell, bytes)| cleared[cell] != **bytes)
        .map(|(cell, _)| [cell.x, cell.z])
        .collect();
    assert_eq!(changed, [[-2, -1], [-1, -1]], "the tiles it reaches");
    let foliage = AssetId::from_text(FOLIAGE_ID);
    let text = |editor: &Editor| editor.documents().any(foliage).expect("open").text().to_owned();
    assert_eq!(text(&editor), GROVE, "the foliage document has no part in it");
    run(&mut editor, &dir, "Undo");
    assert!(tiles(&editor, &grove) == start, "one step takes it back, every tile's bytes");
    run(&mut editor, &dir, "Redo");
    assert!(tiles(&editor, &grove) == cleared, "and makes it again");

    run(&mut editor, &dir, "Save");
    editor.finish_cooks();
    assert_eq!(editor.cooks_landed(), 1, "{:?}", editor.notice());
    for (cell, bytes) in &cleared {
        assert!(grove.tile(*cell).to_bytes() == *bytes, "cell ({}, {}) saved", cell.x, cell.z);
    }
    let after = grown(&grove);
    let gone = before.keys().filter(|id| !after.contains_key(id)).count();
    assert!(gone > 50, "{gone} clumps went");
    for (id, clump) in &before {
        let off = from_stroke(clump.instance.position, -36.0, -12.0, -20.0);
        match after.get(id) {
            // Cover is a sample a metre, so the stroke's edge is within one of its radius.
            Some(kept) => assert!(kept == clump && off > 4.0, "kept as it stood, {off} m away"),
            None => assert!(off < 6.0, "gone {off} m away"),
        }
    }
    assert!(after.keys().all(|id| before.contains_key(id)), "none came");
    assert!(grove.sets() == sets, "and no oak or fern moved");

    // Bare ground outside the meadow's outline grows its grass once the cover says so.
    let sow =
        r#"FoliageStroke(kind: "clump", from: (20.0, -20.0), to: (20.0, -20.0), radius: 6.0, density: 255)"#;
    run(&mut editor, &dir, &format!("{sow}, Save"));
    editor.finish_cooks();
    let sown = grown(&grove);
    let came: Vec<&Placed> =
        sown.iter().filter(|(id, _)| !after.contains_key(id)).map(|(_, at)| at).collect();
    assert!(!came.is_empty(), "grass came");
    assert!(
        came.iter().all(|clump| from_stroke(clump.instance.position, 20.0, 20.0, -20.0) < 7.0),
        "there alone"
    );
    assert!(after.iter().all(|(id, clump)| sown.get(id) == Some(clump)), "what grew before grows on");
}

/// A cell's grass is placed once for the plan and the viewport's preview both, and again only for another cell or
/// another cook: not as the document is edited or the pane drawn at another size, however many frames that takes.
#[test]
fn a_cells_grass_is_placed_once_for_every_frame_that_shows_it() {
    let dir = TestDir::new("once");
    let grove = Grove::on_terrain(&dir.0);
    grove.cook();
    let mut editor = on_the_grove(&grove);
    editor.cook_with(Box::new(StandIn(grove.clone())));
    run(&mut editor, &dir, "OpenPane(Foliage), FoliageCell(Some((-1, -1)))");
    let ctx = egui::Context::default();
    let mut time = 0.0;
    let mut draw = |editor: &mut Editor, width: u32| {
        time += 0.1;
        ctx.run_ui(capture::raw_input(width, 900, time), |ui| editor.ui(ui)).textures_delta.clear();
        assert!(!editor.foliage_preview().expect("a foliage document").expect("a preview").grass.is_empty());
        editor.foliage_plan().map(|(plan, ..)| plan.clone()).expect("a plan")
    };
    draw(&mut editor, 1400);
    let wide = draw(&mut editor, 1400);
    assert_eq!(editor.foliage_grass_placed(), 1, "once for both views");
    let sizes: Vec<u32> = (0..5).map(|step| draw(&mut editor, 1300 - 100 * step).size).collect();
    assert!(sizes.iter().any(|size| *size != wide.size), "plans of other sizes: {sizes:?}");
    for seed in 1..6 {
        run(&mut editor, &dir, &format!(r#"SetProperty(path: "rules[0].seed", value: "{seed}")"#));
        draw(&mut editor, 1400);
    }
    assert_eq!(editor.foliage_grass_placed(), 1, "no edit or size places it again");
    run(&mut editor, &dir, "FoliageCell(Some((-2, -1)))");
    draw(&mut editor, 1400);
    assert_eq!(editor.foliage_grass_placed(), 2, "another cell");
    run(&mut editor, &dir, "Save");
    editor.finish_cooks();
    assert_eq!(editor.cooks_landed(), 1, "{:?}", editor.notice());
    draw(&mut editor, 1400);
    assert_eq!(editor.foliage_grass_placed(), 3, "another cook");
    editor.poll(10.0);
    draw(&mut editor, 1400);
    assert_eq!(editor.foliage_grass_placed(), 3, "polling sees the same cook");
}

/// A stroke of grass that paints nothing says why, and isn't refused: off the terrain, between its samples, where
/// there's nothing of it to clear, and where the cover is as it asks already.
#[test]
fn a_grass_stroke_that_paints_nothing_says_why() {
    let dir = TestDir::new("nothing");
    let grove = Grove::on_terrain(&dir.0);
    grove.cook();
    let mut editor = on_the_grove(&grove);
    let start = tiles(&editor, &grove);
    let stroke = |at: [f32; 2], radius: f32, density: u8| {
        let [x, z] = at;
        format!(
            r#"FoliageStroke(kind: "clump", from: ({x:?}, {z:?}), to: ({x:?}, {z:?}), radius: {radius:?}, density: {density})"#
        )
    };
    for (stroke, why) in [
        (stroke([500.0, 500.0], 4.0, 0), "the terrain has no tile there"),
        (stroke([-20.5, -20.5], 0.5, 0), "it's too thin to hold one of the cover's samples"),
        (stroke([20.0, -20.0], 4.0, 0), "none of its cover is there to clear"),
        (stroke([-20.0, -20.0], 2.0, 255), "the cover there is at 255 on its layer already"),
    ] {
        run(&mut editor, &dir, &stroke);
        let notice = editor.notice().unwrap_or_else(|| panic!("{stroke} says nothing"));
        assert!(!notice.trouble, "{}", notice.text);
        assert!(
            notice.text.starts_with(&format!("the stroke of `clump` painted nothing: {why}")),
            "{}",
            notice.text
        );
        assert!(tiles(&editor, &grove) == start, "{stroke}");
    }
    run(&mut editor, &dir, &stroke([-20.0, -20.0], 2.0, 0));
    assert!(editor.notice().is_none(), "one that paints says nothing");
}

/// Closing a foliage document whose grass was stroked asks, and names the terrain's tiles, which stay open with the
/// stroke if it's closed without saving.
#[test]
fn closing_a_document_names_the_tiles_its_grass_was_stroked_into() {
    let dir = TestDir::new("close");
    let grove = Grove::on_terrain(&dir.0);
    grove.cook();
    let mut editor = on_the_grove(&grove);
    let clear =
        r#"FoliageStroke(kind: "clump", from: (-20.0, -20.0), to: (-12.0, -20.0), radius: 4.0, density: 0)"#;
    run(&mut editor, &dir, &format!("{clear}, Close"));
    let stroked = tiles(&editor, &grove);
    let note = editor.closing_note().expect("it asks, and names them");
    let why =
        "stays open with its unsaved terrain edits, strokes of grass or others, since the zone's terrain";
    assert!(note.contains(why), "{note}");
    run(&mut editor, &dir, "CloseWithoutSaving");
    assert!(editor.documents().any(AssetId::from_text(FOLIAGE_ID)).is_none(), "closed");
    assert!(tiles(&editor, &grove) == stroked, "the terrain's tiles keep the stroke");
}

/// A grass brush on the viewport (M6 T13b's) saves the terrain's tiles at its end, as a brush on the terrain does.
#[test]
fn a_grass_brushs_end_saves_the_terrains_tiles() {
    let dir = TestDir::new("brush");
    let grove = Grove::on_terrain(&dir.0);
    grove.cook();
    let before = grove.tile(CellCoord { x: -1, z: -1 });
    let mut editor = on_the_grove(&grove);
    editor.cook_with(Box::new(StandIn(grove.clone())));
    run(
        &mut editor,
        &dir,
        r#"Open("content/g/grove.zone.ron"), Brush(Some((paints: Foliage(kind: "clump", density: 0), radius: 4.0, strength: 1.0, falloff: 0.5))),
        BrushDown(from: (-20.0, 50.0, -20.0), toward: (0.0, -1.0, 0.0), pressure: 1.0),
        BrushTo(from: (-10.0, 50.0, -20.0), toward: (0.0, -1.0, 0.0), pressure: 1.0), BrushUp"#,
    );
    editor.finish_cooks();
    assert_eq!(editor.cooks_landed(), 1, "its end saved and cooked: {:?}", editor.notice());
    assert_ne!(grove.tile(CellCoord { x: -1, z: -1 }).cover, before.cover, "the tile's file has the stroke");
}

/// What can't show or take grass says why by name: a zone with no terrain, whose plan has none and whose stroke is
/// refused with what to do instead, and a cook without a cell's tile.
#[test]
fn grass_without_terrain_is_refused_by_name() {
    let dir = TestDir::new("refused");
    let grove = Grove::new(&dir.0);
    grove.cook();
    let zone = format!(
        r#"(type: "sapphire::zone::ZoneDocument", version: 3, data: (grid: (cell_size: 32.0), foliage: Some("{FOLIAGE_ID}"), colliders: Some("{}")))"#,
        foliage_cook::COLLIDERS
    );
    let path = grove.foliage.with_file_name("grove.zone.ron");
    fs::write(&path, zone).expect("the zone");
    let sidecar = sapphire_document::identity::sidecar_text(foliage_cook::ZONE, None);
    fs::write(sapphire_document::identity::sidecar_path(&path), sidecar).expect("its sidecar");
    let (cook, cooked) = find(&grove);
    let why = cooked.grass(&cook, CellCoord { x: -1, z: -1 }).expect_err("no terrain");
    assert_eq!(why, "grass grows on terrain alone, and the zone has none");
    let mut editor = on_the_grove(&grove);
    let stroke =
        r#"FoliageStroke(kind: "clump", from: (-8.0, -8.0), to: (-8.0, -8.0), radius: 2.0, density: 0)"#;
    let why = refused(&mut editor, stroke);
    assert!(
        why.contains("`clump` is grass, which grows on terrain alone, and the zone names none: give the zone a `terrain`"),
        "{why}"
    );
    assert_eq!(editor.documents().any(AssetId::from_text(FOLIAGE_ID)).expect("open").text(), GROVE);
}

/// What a stroke of each kind writes: a rule's kind the document's tiles, a grass's the cover of the layers it grows
/// on, the first whose outline holds the ground and else the first. No document has a kind that both place.
#[test]
fn a_kind_is_stroked_by_what_places_it() {
    let read = |text: &str| FoliageDocument::from_ron(text).expect("it reads");
    let document = read(&GROVE.replacen(r#"on: ["meadow"]"#, r#"on: ["meadow", "wood"]"#, 1));
    assert_eq!(stroked_into(&document, "oak"), Ok(StrokedInto::Tiles));
    let Ok(StrokedInto::Cover(layers)) = stroked_into(&document, "clump") else { panic!("grass") };
    assert_eq!(layers, [1, 0], "in the order its grass names them");
    assert_eq!(cover_layer(&document, &layers, [-20.0, -20.0]), 1, "in both outlines, the first");
    assert_eq!(cover_layer(&document, &layers, [20.0, 20.0]), 0, "in the wood's alone");
    assert_eq!(cover_layer(&document, &layers, [10.0, 10.0]), 1, "in the wood's pond, so in neither");
    let why = stroked_into(&document, "birch").expect_err("no such kind");
    assert_eq!(why, "`birch` isn't one of the document's kinds");
    let both = FoliageDocument::from_ron(&GROVE.replacen(r#"kind: "fern""#, r#"kind: "clump""#, 1));
    let why = both.expect_err("placed twice").to_string();
    assert!(why.contains("grass[0].kind") && why.contains("`clump` is a rule's kind too"), "{why}");
}

/// What placing a cell's grass for the plan costs (M6 G8's count): the densest cell of a cook's foliage, its clumps and
/// the milliseconds [`CookedFoliage::grass`] takes over them, read from the packs each time as the pane does. The cook
/// is `SAPPHIRE_GRASS_COOK`'s, whose first zone with grass on a terrain it measures. Worth reading optimized and on a
/// quiet machine: `--profile tools`, with `--nocapture`.
#[test]
#[ignore = "measures a cook named by SAPPHIRE_GRASS_COOK"]
#[allow(clippy::print_stdout, reason = "with --nocapture, its numbers are what it is run for")]
fn what_the_densest_cells_grass_costs() {
    let dir = env::var_os("SAPPHIRE_GRASS_COOK").expect("SAPPHIRE_GRASS_COOK names a cook's folder");
    let cook = Cook::open(&PathBuf::from(dir)).expect("a cook");
    let densest = |cooked: &CookedFoliage| {
        let clumps = |cell: &CellCoord| cooked.grass(&cook, *cell).map_or(0, |clumps| clumps.len());
        cooked.cells.iter().map(|(cell, _)| (clumps(cell), *cell)).max()
    };
    let found = cook.of_kind(sapphire_assets::AssetKind::Foliage).into_iter().find_map(|foliage| {
        let cooked = CookedFoliage::find(&cook, foliage).expect("it reads")?;
        let (clumps, cell) = densest(&cooked)?;
        (clumps > 0).then_some((cooked, clumps, cell))
    });
    let (cooked, clumps, cell) = found.expect("a zone with grass on a terrain");
    let mut times: Vec<f64> = (0..15)
        .map(|_| {
            let stopwatch = sapphire_time::Stopwatch::start();
            assert_eq!(cooked.grass(&cook, cell).expect("its grass").len(), clumps);
            stopwatch.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    times.sort_by(f64::total_cmp);
    println!(
        "cell ({}, {}) of {} m: {clumps} clumps, {:.2} ms median, {:.2} ms most",
        cell.x, cell.z, cooked.grid.cell_size, times[7], times[14]
    );
}

/// The grove, its zone, and another zone sharing its foliage on ground of its own, one tile of it.
fn two_zones(dir: &TestDir) -> (Grove, PathBuf, PathBuf) {
    use sapphire_document::identity::{sidecar_path, sidecar_text};
    let grove = Grove::on_terrain(&dir.0);
    let write = |name: &str, id: AssetId, bytes: &[u8]| {
        let path = grove.foliage.with_file_name(name);
        fs::write(&path, bytes).expect("source");
        fs::write(sidecar_path(&path), sidecar_text(id, None)).expect("sidecar");
        path
    };
    let zone = grove.foliage.with_file_name("grove.zone.ron");
    let terrain = AssetId::from_bytes([2; 16]);
    let tile = AssetId::from_bytes([3; 16]);
    let other = write(
        "other.zone.ron",
        AssetId::from_bytes([1; 16]),
        fs::read_to_string(&zone)
            .expect("zone")
            .replace(&foliage_cook::TERRAIN.to_string(), &terrain.to_string())
            .as_bytes(),
    );
    write(
        "other.terrain.ron",
        terrain,
        format!(
            r#"(type:"sapphire::zone::TerrainDocument",version:1,data:(
        spacing:1.0,heights:(min:0.0,max:64.0),layers:"{}",cells:(min:(-1,-1),max:(-1,-1)),
        tiles:[(cell:(-1,-1),tile:"{tile}")]))"#,
            foliage_cook::LAYERS
        )
        .as_bytes(),
    );
    let cell = CellCoord { x: -1, z: -1 };
    write("other.-1.-1.tile", tile, &grove.tile(cell).to_bytes());
    (grove, zone, other)
}

#[test]
fn grass_uses_the_initiating_zones_terrain_and_history() {
    let dir = TestDir::new("shared");
    let (grove, zone, other) = two_zones(&dir);
    let cell = CellCoord { x: -1, z: -1 };
    let original = grove.tile(cell).to_bytes();
    let other_tile = zone.with_file_name("other.-1.-1.tile");
    let mut editor = on_the_grove(&grove);
    let clear = r#"FoliageStroke(kind:"clump", from:(-20.0,-20.0), to:(-20.0,-20.0), radius:4.0, density:0)"#;
    assert!(refused(&mut editor, clear).contains("different ground"));
    editor.run(Command::Open(other)).expect("other zone");
    editor.run(Command::Open(zone)).expect("grove zone");
    for stroke in [
        clear,
        r#"Brush(Some((paints: Foliage(kind:"clump", density:0), radius:4.0, strength:1.0, falloff:0.5))),
        BrushDown(from:(-20.0,50.0,-20.0),toward:(0.0,-1.0,0.0),pressure:1.0), BrushUp"#,
    ] {
        run(&mut editor, &dir, stroke);
        let changed = tiles(&editor, &grove);
        assert!(changed[&cell] != original);
        run(&mut editor, &dir, "Undo");
        assert!(tiles(&editor, &grove)[&cell] == original);
        run(&mut editor, &dir, "Redo, SaveAll");
        assert!(grove.tile(cell).to_bytes() == changed[&cell]);
        assert!(fs::read(&other_tile).expect("other ground") == original);
        run(&mut editor, &dir, "Undo, SaveAll");
    }
}

/// Either zone may be the first open one that names the foliage, and the grass be stroked on the other's ground.
#[test]
fn closing_foliage_names_the_grass_stroked_on_any_zones_ground() {
    let dir = TestDir::new("shared_close");
    let (grove, zone, other) = two_zones(&dir);
    let mut editor = on_the_grove(&grove);
    editor.run(Command::Open(other.clone())).expect("other zone");
    for (zone, tile) in [(zone, "hills.-1.-1.tile"), (other, "other.-1.-1.tile")] {
        editor.run(Command::Open(zone)).expect("the zone");
        let clear =
            r#"FoliageStroke(kind:"clump", from:(-20.0,-20.0), to:(-20.0,-20.0), radius:4.0, density:0)"#;
        run(&mut editor, &dir, clear);
        editor.run(Command::Open(grove.foliage.clone())).expect("the foliage");
        editor.request_close();
        let note = editor.closing_note().unwrap_or_else(|| panic!("closed with {tile} unsaved"));
        assert!(note.contains(tile), "{note}");
        run(&mut editor, &dir, "CancelClose, SaveAll");
    }
}

#[test]
fn a_stroke_does_not_depend_on_the_first_tile_elsewhere() {
    let dir = TestDir::new("distant");
    let grove = Grove::on_terrain(&dir.0);
    let mut editor = on_the_grove(&grove);
    run(&mut editor, &dir, r#"Open("content/g/hills.terrain.ron")"#);
    let local = "TerrainEdit(edit:Raise(1.0), centre:(8.0,8.0), radius:2.0, strength:1.0, falloff:0.5)";
    run(&mut editor, &dir, local);
    let first = Grove::tile_id(CellCoord { x: -2, z: -2 });
    assert!(editor.documents().binary(first).is_none());
    fs::remove_file(grove.foliage.with_file_name("hills.-2.-2.tile")).expect("missing distant file");
    run(&mut editor, &dir, local);
    let why = refused(&mut editor, &local.replace("(8.0,8.0)", "(-56.0,-56.0)"));
    assert!(why.contains("hills.-2.-2.tile") || why.contains(&first.to_string()), "{why}");
}

#[test]
fn oblique_brush_rays_follow_the_bounds_of_only_the_changed_tiles() {
    use sapphire_editor::{
        gizmo::Ray,
        ground::{Heights, Meeting},
    };
    use sapphire_math::Vec3;
    let dir = TestDir::new("ridge");
    let grove = Grove::on_terrain(&dir.0);
    let mut editor = on_the_grove(&grove);
    run(&mut editor, &dir, r#"Open("content/g/hills.terrain.ron")"#);
    let mut heights = Heights::default();
    let ray = Ray { origin: Vec3::new(-62.0, 1.0, -56.0), direction: Vec3::X };
    let mut cast = |editor: &Editor| {
        let (_, hit) = heights.cast(editor.documents(), foliage_cook::TERRAIN, ray).expect("field");
        (hit, heights.cells_read())
    };
    let count = Grove::land().count() as u64;
    for _ in 0..8 {
        assert_eq!(cast(&editor), (Meeting::Nothing, count));
    }
    run(
        &mut editor,
        &dir,
        "TerrainEdit(edit:Raise(2.0), centre:(-56.0,-56.0), radius:2.0, strength:1.0, falloff:0.5)",
    );
    let (hit, read) = cast(&editor);
    assert!(matches!(hit, Meeting::At { .. }));
    assert_eq!(read, count + 1);
    run(&mut editor, &dir, "Undo");
    assert_eq!(cast(&editor), (Meeting::Nothing, count + 2));
}

#[test]
fn the_terrain_brush_refuses_a_wrong_document_and_a_failed_press_ends_its_gesture() {
    use sapphire_editor::brush::BrushSettings;
    let dir = TestDir::new("bad_press");
    let grove = Grove::on_terrain(&dir.0);
    let path = grove.foliage.with_file_name("hills.terrain.ron");
    let terrain = fs::read_to_string(&path).expect("terrain");
    fs::write(&path, format!("{}tiles: []))", terrain.split_once("tiles:").expect("tiles").0))
        .expect("empty terrain");
    let mut editor = on_the_grove(&grove);
    run(&mut editor, &dir, r#"Open("content/g/grove.zone.ron")"#);
    let arm = || Command::Brush(Some(BrushSettings::default()));
    editor
        .run(Command::SetProperty { path: "terrain".to_owned(), value: format!(r#"Some("{FOLIAGE_ID}")"#) })
        .expect("name the open foliage as terrain");
    assert!(editor.run(arm()).expect_err("wrong kind").contains("Terrain"));
    assert!(editor.brush().is_none());
    run(&mut editor, &dir, "Undo");
    editor.run(arm()).expect("the terrain document");
    let ray = "from:(8.0,10.0,8.0),toward:(0.0,-1.0,0.0),pressure:1.0";
    assert!(refused(&mut editor, &format!("BrushDown({ray})")).contains("no tiles"));
    assert!(!editor.documents().in_gesture());
    assert!(refused(&mut editor, &format!("BrushTo({ray})")).contains("no stroke"));
    assert_eq!(editor.brush_stats().dabs, 0);
}

#[test]
fn a_detached_brush_requires_rearming_even_after_undo() {
    let dir = TestDir::new("detach");
    let grove = Grove::on_terrain(&dir.0);
    let mut editor = on_the_grove(&grove);
    run(&mut editor, &dir, r#"Open("content/g/grove.zone.ron")"#);
    let before = tiles(&editor, &grove);
    for (paints, field) in [
        ("Terrain(Raise(0.5))", "terrain"),
        (r#"Foliage(kind:"clump", density:0)"#, "terrain"),
        (r#"Foliage(kind:"clump", density:0)"#, "foliage"),
    ] {
        run(
            &mut editor,
            &dir,
            &format!(
                r#"Brush(Some((paints:{paints}, radius:4.0, strength:1.0, falloff:0.5))),
            SetProperty(path:"{field}", value:"None")"#
            ),
        );
        let down = "BrushDown(from:(-20.0,50.0,-20.0),toward:(0.0,-1.0,0.0),pressure:1.0)";
        assert!(refused(&mut editor, down).contains("take up the brush again"));
        run(&mut editor, &dir, "BrushUp, Undo");
        assert!(editor.brush().is_none());
        assert!(tiles(&editor, &grove) == before);
    }
    assert_eq!(editor.brush_stats().dabs, 0);
}

#[test]
fn a_standalone_terrain_edit_invalidates_its_tiles_redo() {
    let dir = TestDir::new("redo");
    let grove = Grove::on_terrain(&dir.0);
    let mut editor = on_the_grove(&grove);
    run(
        &mut editor,
        &dir,
        r#"Open("content/g/hills.terrain.ron"),
        TerrainEdit(edit:Raise(1.0), centre:(-32.0,-20.0), radius:4.0, strength:1.0, falloff:0.5), Undo"#,
    );
    assert!(editor.history_labels().1.is_some());
    run(&mut editor, &dir, r#"SetProperty(path:"heights.max",value:"80.0")"#);
    assert!(editor.history_labels().1.is_none());
}
