//! The navigation bake over terrain (M6 W12c): the test terrain's navmesh, cooked in a zone on both cooks, keeps off
//! its hole and its no-navigation squares, joins its hills to its valley and leaves its cliff's top apart, and sends
//! a character only where W12b's collision stands; its key holds the field and the no-navigation bits; and terrain
//! alone is ground enough to bake. W12a's `terrain_tests` cook the field, W12b's `terrain_ground_tests` stand on it.

use std::io::Write as _;
use std::sync::Arc;

use glam::Vec3;
use sapphire_gameplay::zone::zone_statics;
use sapphire_nav::{FunnelEnd, Location, NavGraph, PathSearch, Reach, RouteEnd, straighten};
use sapphire_navmesh::NavMesh;
use sapphire_physics::PhysicsWorld;
use sapphire_serialize::cooked::AlignedVec;
use sapphire_zone::grid::Grid;
use sapphire_zone::terrain::{CellRange, Control, TileFile, metres};

use super::clip_tests::{Tree, by_id};
use super::*;
use crate::nav::BakeSettings;
use crate::terrain::{self, Generated};
use crate::test_util::read_aligned;
use crate::zone::terrain::FieldHeights;

const ZONE: AssetId = AssetId::from_bytes([0x73; 16]);

/// The test terrain's cells: two by two of 16 m, as W12a's and W12b's tests cook it.
const CELLS: CellRange = CellRange { min: [0, 0], max: [1, 1] };
const GRID: Grid = Grid { cell_size: 16.0 };

/// The squares of cell (1, 1) this module paints no-navigation, `[first, past]` along X and along Z in the cell:
/// 3 m by 4 m of hillside, (17, 20) to (20, 24) in the world.
const NO_NAVIGATION: [[u32; 2]; 2] = [[1, 4], [4, 8]];

/// The generator's hole in cell (0, 0), as world squares `[first, past]` along X and along Z (`terrain.rs`).
const HOLE: [[i32; 2]; 2] = [[4, 7], [4, 6]];

/// On a hill, in the valley's floor and on the cliff's top, as W12b's tests stand characters (`ground_tests`).
const HILL: [f32; 2] = [20.0, 8.0];
const VALLEY: [f32; 2] = [8.3, 20.0];
const CLIFF_TOP: [f32; 2] = [28.0, 28.0];

fn navigation_id() -> AssetId {
    ZONE.sub_asset(zone::NAVIGATION_PART)
}

/// Paints [`NO_NAVIGATION`] on cell (1, 1)'s tile among `files`.
fn paint_no_navigation(files: &mut [Generated]) {
    let file = files.iter_mut().find(|file| file.path.ends_with("hills.1.1.tile")).expect("generated");
    let mut tile = TileFile::read(&file.bytes).expect("reads");
    for j in NO_NAVIGATION[1][0]..NO_NAVIGATION[1][1] {
        for i in NO_NAVIGATION[0][0]..NO_NAVIGATION[0][1] {
            let at = tile.index_of(i, j);
            tile.control[at] |= Control::NO_NAVIGATION;
        }
    }
    file.bytes = tile.to_bytes();
}

/// The generated ground at the sample nearest `(x, z)`, in metres: where a seed stands.
fn sample_height(files: &[Generated], x: f32, z: f32) -> f32 {
    let document = files.iter().find(|file| file.path.ends_with(".terrain.ron")).expect("generated");
    let heights = terrain::read_document(&document.bytes).expect("reads").heights;
    let tile = |name: &str| {
        let file = files.iter().find(|file| file.path.ends_with(name)).expect("generated");
        TileFile::read(&file.bytes).expect("reads")
    };
    let size = (tile("hills.0.0.tile").side - 1) as f32;
    let (cx, cz) = ((x / size).floor() as i32, (z / size).floor() as i32);
    let (i, j) = ((x - cx as f32 * size).round() as u32, (z - cz as f32 * size).round() as u32);
    metres(tile(&format!("hills.{cx}.{cz}.tile")).height(i, j), heights.min, heights.max)
}

/// A tree with the test terrain over `cells` of `grid`, its no-navigation squares painted, under `ground/` and a
/// zone naming it with a navmesh over the whole of it seeded at `seeds`, and `colliders` besides if it names any.
fn terrain_zone(
    name: &str,
    grid: Grid,
    cells: CellRange,
    seeds: &[[f32; 2]],
    colliders: &str,
) -> (Tree, Vec<Generated>) {
    let tree = Tree::new(name);
    let mut files = terrain::generate("hills", grid, cells).expect("generates");
    paint_no_navigation(&mut files);
    terrain::write(&tree.content().join("ground"), &files).expect("writes");
    let seeds: Vec<String> =
        (seeds.iter()).map(|&[x, z]| format!("({x:?}, {:?}, {z:?})", sample_height(&files, x, z))).collect();
    let terrain = files.iter().find(|file| file.path.ends_with(".terrain.ron")).expect("generated").sidecar.0;
    let size = grid.cell_size;
    let (min, max) =
        (cells.min.map(|cell| cell as f32 * size), cells.max.map(|cell| (cell + 1) as f32 * size));
    let text = format!(
        r##"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: {size:?}), terrain: Some("{terrain}"), {colliders}
            navigation: Some((min: {:?}, max: {:?}, seeds: [{}]))))"##,
        (min[0], min[1]),
        (max[0], max[1]),
        seeds.join(", "),
    );
    let path = tree.write("hills.zone.ron", text.as_bytes());
    tree.sidecar(&path, ZONE, ImportSettings::Zone(zone::ZoneSettings::default()));
    (tree, files)
}

/// [`terrain_zone`] over two by two cells of 16 m, seeded on the hill and on the cliff's top.
fn nav_tree(name: &str, colliders: &str) -> (Tree, Vec<Generated>) {
    terrain_zone(name, GRID, CELLS, &[HILL, CLIFF_TOP], colliders)
}

fn cook_on(tree: &Tree, cook: Cook, out: &str) -> Result<CookReport, CookError> {
    let cache = tree.dir.path().join(format!("cache-{out}"));
    let options = CookOptions { cook, cache: Some(&cache), locked: true, editor: false };
    cook_dir_on(&tree.content(), &tree.dir.path().join(out), &options, 4)
}

fn graph_of(navmesh: &AlignedVec) -> NavGraph {
    NavGraph::new(NavMesh::read(navmesh).expect("reads"))
}

/// Whether any polygon of `graph` stands over `(x, z)`, at any height.
fn over(graph: &NavGraph, x: f32, z: f32) -> bool {
    graph.locate(Vec3::new(x, 0.0, z), Reach { across: 0.0, vertical: 1000.0 }).is_some()
}

/// Whether any polygon of `graph` reaches over the world square `[x, x + 1] × [z, z + 1]`, sampled every 5 cm a
/// centimetre inside its edges, where its neighbours' polygons may meet it.
fn over_square(graph: &NavGraph, x: i32, z: i32) -> bool {
    let at = |base: i32, step: u32| base as f32 + 0.01 + 0.98 * step as f32 / 20.0;
    (0..=20).any(|k| (0..=20).any(|l| over(graph, at(x, k), at(z, l))))
}

/// Where `[x, z]` is on `graph`, at the generated ground's height there.
fn locate(graph: &NavGraph, files: &[Generated], [x, z]: [f32; 2]) -> Location {
    let point = Vec3::new(x, sample_height(files, x, z), z);
    graph.locate(point, Reach::CHARACTER).unwrap_or_else(|| panic!("{point} isn't on the navmesh"))
}

/// The corners a character walks from `from` to `to`, if there's a way.
fn walk(graph: &NavGraph, from: Location, to: Location) -> Result<Vec<Vec3>, RouteEnd> {
    let mut corridor = vec![0; graph.polygon_count()];
    let route = PathSearch::new(graph, u32::MAX).find(graph, from, to, &mut corridor);
    if route.end != RouteEnd::Reached {
        return Err(route.end);
    }
    let mut corners = vec![Vec3::ZERO; 512];
    let polygons = &corridor[..route.polygons as usize];
    let (count, end) = straighten(graph, polygons, from.position, to.position, &mut corners);
    assert_eq!(end, FunnelEnd::Whole);
    corners.truncate(count as usize);
    Ok(corners)
}

#[test]
fn a_patrol_and_encounter_share_a_spawner_over_terrain_alone() {
    const YARD: AssetId = AssetId::from_bytes([0x72; 16]);
    let (tree, files) = nav_tree("terrain-nav-encounter", "");
    let path = tree.content().join("hills.zone.ron");
    let text = fs::read_to_string(&path).expect("zone");
    let hill = sample_height(&files, 20.0, 8.0);
    let beside = sample_height(&files, 21.0, 8.0);
    let fields = format!(
        r#"
        spawners: [(name: "gate", position: (20.0,{hill:?},8.0), spawns: "warrior", patrol: Some("walk"))],
        splines: [(name: "walk", points: [(20.0,{hill:?},8.0),(21.0,{beside:?},8.0)])],
        triggers: [(name: "yard", position: (20.0,{hill:?},8.0), volume: Sphere(radius: 2.0), event: "enter")],
        encounters: ["{YARD}"],
        navigation:"#
    );
    tree.write_at(&path, text.replace("navigation:", &fields).as_bytes());
    let path = tree.write(
        "yard.encounter.ron",
        br#"(type:"sapphire::zone::EncounterDocument", version:1,
        data:(starts_on:"enter", faction:2, tokens:1, waves:[(when:Start,spawners:["gate"])]))"#,
    );
    tree.sidecar(&path, YARD, ImportSettings::Encounter(encounter::EncounterSettings::default()));
    for (cook, out) in [(Cook::Desktop, "desktop"), (Cook::Mobile, "mobile")] {
        for _ in 0..2 {
            let report = cook_on(&tree, cook, out).expect("cold and warm cooks");
            let zone = read_aligned(&by_id(&report, ZONE).output);
            let simulation = &Zone::read(&zone).expect("zone").simulation;
            assert_eq!(simulation.patrols.len(), 1);
            let encounter = read_aligned(&by_id(&report, YARD).output);
            Encounter::read(&encounter).expect("encounter").check_in(simulation).expect("resolved");
            NavMesh::read(&read_aligned(&by_id(&report, navigation_id()).output)).expect("navmesh");
        }
    }
}

#[test]
fn the_test_terrains_navmesh_keeps_off_its_holes_and_no_navigation_and_walks_where_its_collision_stands() {
    let (tree, files) = nav_tree("terrain-nav", "");
    let desktop = cook_on(&tree, Cook::Desktop, "desktop").expect("cooks");
    let mobile = cook_on(&tree, Cook::Mobile, "mobile").expect("cooks");
    let navmesh = read_aligned(&by_id(&desktop, navigation_id()).output);
    let on_mobile = read_aligned(&by_id(&mobile, navigation_id()).output);
    assert!(navmesh.as_slice() == on_mobile.as_slice(), "one navmesh from either cook");
    let zone = read_aligned(&by_id(&desktop, ZONE).output);
    let cooked = Zone::read(&zone).expect("reads");
    assert_eq!(cooked.simulation.navigation.as_ref().copied(), Some(navigation_id()));
    // The graph as the runtime builds it: its ground polygons' heights from the zone's field.
    let field = cooked.simulation.terrain.as_ref().expect("the zone has terrain");
    let owned = sapphire_serialize::rkyv::deserialize::<
        sapphire_zone::terrain::CookedTerrainField,
        sapphire_serialize::rkyv::rancor::Error,
    >(field)
    .expect("deserializes");
    let planes = graph_of(&navmesh);
    let graph = graph_of(&navmesh).with_ground_heights(Arc::new(FieldHeights(owned)));
    assert!(graph.polygon_count() > 0);
    assert!(
        (0..graph.polygon_count() as u32).all(|polygon| graph.is_ground(polygon)),
        "terrain alone: all ground"
    );
    // The editor outlines each polygon a line a side (M6 T11): the whole navmesh fits the room debug draw keeps a
    // thread a frame, so none of it is dropped.
    let sides: usize = (0..graph.polygon_count() as u32).map(|polygon| graph.polygon(polygon).count()).sum();
    #[allow(clippy::print_stdout, reason = "with --nocapture, the count the editor's room is held to")]
    {
        println!("the test terrain's navmesh: {} polygons, {sides} sides", graph.polygon_count());
    }
    assert!(sides <= sapphire_core::debug_draw::THREAD_BUFFER, "{sides} sides past debug draw's room");

    // No polygon over the hole or the no-navigation squares.
    for z in HOLE[1][0]..HOLE[1][1] {
        for x in HOLE[0][0]..HOLE[0][1] {
            assert!(!over_square(&graph, x, z), "a polygon over the hole's square ({x}, {z})");
        }
    }
    for j in NO_NAVIGATION[1][0]..NO_NAVIGATION[1][1] {
        for i in NO_NAVIGATION[0][0]..NO_NAVIGATION[0][1] {
            let (x, z) = (16 + i as i32, 16 + j as i32);
            assert!(!over_square(&graph, x, z), "a polygon over the no-navigation square ({x}, {z})");
        }
    }
    // Kept off, not cut out: the hillside round them is walked to within a little more than a radius.
    let settings = BakeSettings::CHARACTER;
    let near = settings.agent_radius + 2.0 * settings.cell_size;
    let beside = [(16.0 + 1.0 - near, 22.0), (16.0 + 4.0 + near, 22.0), (18.5, 16.0 + 4.0 - near)];
    for (x, z) in beside {
        assert!(over(&graph, x, z), "the ground beside the no-navigation squares at ({x}, {z})");
    }

    // The hill reaches the valley; the cliff's top, 6 m up, reaches neither.
    let (hill, valley, top) =
        (locate(&graph, &files, HILL), locate(&graph, &files, VALLEY), locate(&graph, &files, CLIFF_TOP));
    let corners = walk(&graph, hill, valley).expect("the hill reaches the valley");
    assert_eq!(walk(&graph, top, valley), Err(RouteEnd::Unreachable), "down the cliff");
    assert_eq!(walk(&graph, hill, top), Err(RouteEnd::Unreachable), "up the cliff");

    // A character sent along the way stays on the collision world's ground: a floor under every corner within a
    // climb and a row of the corner's height, and under every 10 cm between them.
    let world = PhysicsWorld::new(zone_statics(None, Some(field), &[]).expect("good"), 1).expect("builds");
    let tolerance = settings.climb + settings.cell_height;
    let mut worst = 0.0f32;
    for corner in &corners {
        let floor =
            world.floor_below(*corner + Vec3::Y, 4.0).unwrap_or_else(|| panic!("no floor under {corner}"));
        worst = worst.max((corner.y - floor).abs());
        assert!((corner.y - floor).abs() <= tolerance, "{corner} over a floor at {floor}");
    }
    for pair in corners.windows(2) {
        let steps = (pair[0].distance(pair[1]) / 0.1).ceil() as u32;
        for step in 0..=steps {
            let at = pair[0].lerp(pair[1], step as f32 / steps as f32);
            assert!(world.floor_below(at + Vec3::Y * 4.0, 12.0).is_some(), "no floor under {at}");
        }
    }
    // A polygon's plane is its corners' fan, a chord under a hill's crown or over a valley's floor, metres off
    // somewhere; a ground polygon's height is the field's, so everywhere over the mesh, every 25 cm, it stands on
    // the collision world's ground, and a character standing anywhere on it is found on it.
    let mut farthest = (0.0f32, Vec3::ZERO);
    let mut plane_farthest = 0.0f32;
    let anywhere = Reach { across: 0.0, vertical: 1000.0 };
    for k in 0..=128 {
        for l in 0..=128 {
            let (x, z) = (k as f32 * 0.25, l as f32 * 0.25);
            let Some(floor) = world.floor_below(Vec3::new(x, 100.0, z), 200.0) else { continue };
            if let Some(on) = graph.locate(Vec3::new(x, floor, z), anywhere)
                && (on.position.y - floor).abs() > farthest.0
            {
                farthest = ((on.position.y - floor).abs(), on.position);
            }
            if let Some(on) = planes.locate(Vec3::new(x, floor, z), anywhere) {
                plane_farthest = plane_farthest.max((on.position.y - floor).abs());
            }
        }
    }
    assert!(farthest.0 <= 1e-3, "the mesh stands {} m off the ground at {}", farthest.0, farthest.1);
    assert!(plane_farthest > Reach::CHARACTER.vertical, "the planes stand at most {plane_farthest} m off");
    writeln!(
        io::stdout(),
        "TERRAIN-NAV {} polygons, {} bytes; hill to valley {} corners, the worst {worst:.3} m off its floor; \
         the mesh at most {:.3} m off the ground, at {}, its planes {plane_farthest:.3} m",
        graph.polygon_count(),
        navmesh.len(),
        corners.len(),
        farthest.0,
        farthest.1,
    )
    .expect("prints");
}

/// The navmesh's key holds the field and the no-navigation bits: a height edit or a paint of no-navigation bakes
/// again, a paint of tint doesn't, and what bakes again over an edit is a whole bake's bytes.
#[test]
fn a_height_edit_or_a_no_navigation_paint_bakes_the_navmesh_again_and_a_tint_doesnt() {
    let (tree, files) = nav_tree("terrain-nav-key", "");
    cook_on(&tree, Cook::Desktop, "out").expect("cooks");
    let path = tree
        .content()
        .join("ground")
        .join(&files.iter().find(|file| file.path.ends_with("hills.1.0.tile")).expect("generated").path);
    let edit = |change: fn(&mut TileFile)| {
        let mut tile = TileFile::read(&fs::read(&path).unwrap()).unwrap();
        change(&mut tile);
        fs::write(&path, tile.to_bytes()).unwrap();
        cook_on(&tree, Cook::Desktop, "out").expect("cooks")
    };
    let status = |report: &CookReport| by_id(report, navigation_id()).status;
    let tinted = edit(|tile| tile.tint[40] = [10, 20, 30, 255]);
    assert_eq!(status(&tinted), CookStatus::UpToDate, "a tint");
    let painted = edit(|tile| {
        let at = tile.index_of(4, 4);
        tile.control[at] = Control { base: 3, ..Control::unpack(tile.control[at]) }.pack();
    });
    assert_eq!(status(&painted), CookStatus::UpToDate, "a layer");
    let raised = edit(|tile| tile.heights[17 * 4 + 4] += 2_000);
    assert_eq!(status(&raised), CookStatus::Cooked, "a height");
    let kept_off = edit(|tile| tile.control[17 * 8 + 8] |= Control::NO_NAVIGATION);
    assert_eq!(status(&kept_off), CookStatus::Cooked, "a no-navigation square");
    let held = fs::read(&by_id(&kept_off, navigation_id()).output).unwrap();
    let whole = cook_on(&tree, Cook::Desktop, "whole").expect("cooks");
    assert_eq!(held, fs::read(&by_id(&whole, navigation_id()).output).unwrap(), "as a whole bake makes it");
}

/// Terrain alone is ground enough to bake; with colliders too, the bake reads both, and a box standing on the hill
/// keeps polygons off its own ground.
#[test]
fn terrain_alone_bakes_and_colliders_join_it() {
    let (alone, _) = nav_tree("terrain-nav-alone", "");
    let report = cook_on(&alone, Cook::Desktop, "out").expect("terrain alone bakes");
    let bare = graph_of(&read_aligned(&by_id(&report, navigation_id()).output));
    assert!(over(&bare, HILL[0], HILL[1]));

    // A box standing 3 m over the hill, too tall to climb onto from any side of it, in a collider set.
    const COLLIDERS: AssetId = AssetId::from_bytes([0x74; 16]);
    let (tree, files) = nav_tree("terrain-nav-colliders", &format!(r#"colliders: Some("{COLLIDERS}"),"#));
    let ground = sample_height(&files, HILL[0] - 3.0, HILL[1] + 3.0);
    let set = format!(
        r#"(type: "sapphire::colliders::ColliderDocument", version: 1, data: (colliders: [(name: "crate", shape: Box(half_extents: (1.0, 3.0, 1.0)), position: ({}, {ground:?}, {}), groups: [World])]))"#,
        HILL[0] - 3.0,
        HILL[1] + 3.0,
    );
    let path = tree.write("hills.colliders.ron", set.as_bytes());
    tree.sidecar(&path, COLLIDERS, ImportSettings::Colliders(Default::default()));
    let report = cook_on(&tree, Cook::Desktop, "out").expect("bakes");
    let joined = graph_of(&read_aligned(&by_id(&report, navigation_id()).output));
    assert!(over(&bare, HILL[0] - 3.0, HILL[1] + 3.0), "the hill is walked bare");
    assert!(!over(&joined, HILL[0] - 3.0, HILL[1] + 3.0), "and not under a box standing on it");
    assert!(over(&joined, HILL[0], HILL[1]), "the hill round it still is");
}

/// Terrain standing past the rows every bake has (±1,000 m, `nav::ROWS`) inside `navigation`'s area is refused by
/// that field, naming the range (M6 W12c).
#[test]
fn ground_past_the_bakes_rows_is_refused_by_navigation() {
    let (tree, files) = nav_tree("terrain-nav-rows", "");
    let document = files.iter().find(|file| file.path.ends_with(".terrain.ron")).expect("generated");
    let text = std::str::from_utf8(&document.bytes).expect("text");
    let mut lifted: sapphire_zone::terrain::TerrainDocument =
        sapphire_serialize::from_ron(text).expect("reads");
    (lifted.heights.min, lifted.heights.max) = (lifted.heights.min + 1_100.0, lifted.heights.max + 1_100.0);
    let path = tree.content().join("ground").join(&document.path);
    fs::write(path, sapphire_serialize::to_ron(&lifted).expect("writes")).expect("writes");
    let refused = format!("{:?}", cook_on(&tree, Cook::Desktop, "out").expect_err("past the rows"));
    assert!(refused.contains("navigation") && refused.contains("-1000 to 1000 m"), "{refused}");
}

/// What a navmesh over terrain costs, by count: the test terrain over three by two cells of 64 m, its navmesh's
/// bytes, polygons and tiles a cell, set against the navmeshes' pools at the nature zone's 640 cells and the
/// largest zone's (the simulation half's cap, about 930), and the bake's wall time, as a figure for people only.
/// The bytes a cell are held so the nature zone's 640 cells fit a zone's 4 MiB with a fifth to spare; this is bare
/// terrain, and colliders, trunks and no-navigation patches add. Its graph's heap at runtime is printed beside.
#[test]
fn a_navmesh_over_terrain_costs_by_the_cell() {
    use sapphire_assets::{AssetBudgets, AssetKind};
    let (grid, cells) = (Grid { cell_size: 64.0 }, CellRange { min: [0, 0], max: [2, 1] });
    // The valley's floor, the first column's middle, reaches the hills; the cliff's top stands apart, past the
    // last column's middle.
    let (tree, _) = terrain_zone("terrain-nav-cost", grid, cells, &[[32.0, 64.0], [176.0, 64.0]], "");
    let report = cook_on(&tree, Cook::Desktop, "out").expect("cooks");
    let index = report.assets.iter().position(|asset| asset.id == navigation_id()).expect("baked");
    let bytes = fs::read(&report.assets[index].output).expect("reads").len();
    let navmesh = read_aligned(&report.assets[index].output);
    let polygons = graph_of(&navmesh).polygon_count();
    let mesh = NavMesh::read(&navmesh).expect("reads");
    // `NavGraph::new`'s lists: a position (12 bytes) a vertex; a corner, neighbour (4 each) and middle (12) a
    // corner; a start (4), bounds (16) and ground flag (1) a polygon. Its grid adds a cell's start and a cell
    // entry each polygon spans. Its `PathSearch` pool adds 48 bytes a polygon (stamps, touched, costs, totals,
    // parents, entries, heap and heap positions).
    let heap = 12 * mesh.vertices.len() + 20 * mesh.corners.len() + (21 + 48) * polygons;
    let count = 6.0;
    let tiles =
        (64.0_f32 / (BakeSettings::CHARACTER.tile_cells as f32 * BakeSettings::CHARACTER.cell_size)).powi(2);
    let (per_cell, polygons_per_cell) = (bytes as f64 / count, polygons as f64 / count);
    let pool = |budgets: &AssetBudgets| budgets.resident[AssetKind::NavMesh.index()] as f64;
    let (phones, desktops) = (pool(&AssetBudgets::MOBILE), pool(&AssetBudgets::DESKTOP));
    let mib = |bytes: f64| bytes / f64::from(1u32 << 20);
    let held = zone::terrain::NAVIGATION_BUDGET as f64;
    assert!(
        per_cell * 640.0 <= 0.8 * held,
        "{per_cell:.0} bytes a cell: 640 cells pass 80% of a zone's 4 MiB"
    );
    writeln!(
        io::stdout(),
        "TERRAIN-NAV-HEAP {heap} bytes of graph lists and search pool against {bytes} cooked: {:.0} against {:.0} \
         bytes a polygon",
        heap as f64 / polygons as f64,
        bytes as f64 / polygons as f64,
    )
    .expect("prints");
    writeln!(
        io::stdout(),
        "TERRAIN-NAV-COST {bytes} bytes, {polygons} polygons over 6 cells of 64 m: {per_cell:.0} bytes, \
         {polygons_per_cell:.1} polygons and {tiles} tiles a cell; 640 cells {:.2} MiB, 930 cells {:.2} MiB, \
         {} and {} tiles; pools {:.0} MiB on the phones, {:.0} MiB on the desktops; baked in {:.0} ms",
        mib(per_cell * 640.0),
        mib(per_cell * 930.0),
        640.0 * tiles,
        930.0 * tiles,
        mib(phones),
        mib(desktops),
        report.timings.assets[index].cook.as_secs_f64() * 1000.0,
    )
    .expect("prints");
}

/// A zone's navmesh is held to half the phones' navmeshes pool, 4 MiB, refused by its `navigation`.
#[test]
fn a_zones_navmesh_is_held_to_half_the_phones_pool() {
    use crate::zone::terrain::{NAVIGATION_BUDGET, hold_navigation_to, hold_navigation_to_budget};
    assert_eq!(NAVIGATION_BUDGET, 4 << 20);
    assert!(hold_navigation_to_budget(4 << 20).is_ok());
    let refused = hold_navigation_to(1001, 1000).expect_err("past it").to_string();
    assert!(refused.contains("`navigation`") || refused.contains("navigation"), "{refused}");
    assert!(refused.contains("1001 bytes") && refused.contains("a larger world is more zones"), "{refused}");
}

/// Through the simulation's own loading: a terrain zone loaded as a `ZoneGround` hands its field to its navigation,
/// so a character mid-polygon over rolling ground is found standing on the collision world's ground, where its
/// polygon's plane alone stands metres off and finds no one.
#[test]
fn a_terrain_zone_loaded_for_the_simulation_locates_a_character_at_the_fields_height() {
    let (tree, _) = nav_tree("terrain-nav-ground", "");
    let report = cook_on(&tree, Cook::Desktop, "out").expect("cooks");
    let zone = read_aligned(&by_id(&report, ZONE).output);
    let navmesh = read_aligned(&by_id(&report, navigation_id()).output);
    let ground = sapphire_gameplay::zone::ZoneGround::from_cooked(ZONE, "test", &zone, |id| {
        (id == navigation_id()).then_some(navmesh.as_slice())
    })
    .expect("loads");
    let graph = ground.navigation().expect("it has a navmesh").navigation().graph();
    let planes = graph_of(&navmesh);
    let field = Zone::read(&zone).expect("reads").simulation.terrain.as_ref().expect("terrain");
    let world = PhysicsWorld::new(zone_statics(None, Some(field), &[]).expect("good"), 1).expect("builds");

    // Where a polygon's plane stands farthest off the ground, every 25 cm.
    let anywhere = Reach { across: 0.0, vertical: 1000.0 };
    let mut worst = (0.0f32, Vec3::ZERO);
    for k in 0..=128 {
        for l in 0..=128 {
            let (x, z) = (k as f32 * 0.25, l as f32 * 0.25);
            let Some(floor) = world.floor_below(Vec3::new(x, 100.0, z), 200.0) else { continue };
            if let Some(on) = planes.locate(Vec3::new(x, floor, z), anywhere)
                && (on.position.y - floor).abs() > worst.0
            {
                worst = ((on.position.y - floor).abs(), Vec3::new(x, floor, z));
            }
        }
    }
    let (gap, standing) = worst;
    assert!(gap > Reach::CHARACTER.vertical, "a plane stands {gap} m off, at {standing}");
    assert!(planes.locate(standing, Reach::CHARACTER).is_none(), "by the plane, no one stands at {standing}");
    let found = graph.locate(standing, Reach::CHARACTER).expect("by the field, they're on it");
    assert!(graph.is_ground(found.polygon));
    // The field's height is the collision world's, within the cast's skin.
    assert!(
        (found.position.y - standing.y).abs() <= 1e-3,
        "{} against the floor's {}",
        found.position,
        standing.y
    );
    assert_eq!(Some(found.position.y), field.height_at(standing.x, standing.z));
}

/// The simulation's ground heights, read from the collision world's own fields (`TerrainHeights`, sharing each
/// cell's heights and holes), are the cooked field's `height_at` to the bit: on every sample, on both triangles of
/// every square, over the hole and off the terrain, every 25 cm over the test terrain and a metre past it.
#[test]
fn the_simulations_ground_heights_are_the_cooked_fields_exactly() {
    let (tree, _) = nav_tree("terrain-nav-heights", "");
    let report = cook_on(&tree, Cook::Desktop, "out").expect("cooks");
    let zone = read_aligned(&by_id(&report, ZONE).output);
    let field = Zone::read(&zone).expect("reads").simulation.terrain.as_ref().expect("terrain");
    let statics = zone_statics(None, Some(field), &[]).expect("good");
    let heights = sapphire_gameplay::TerrainHeights::new(field, &statics).expect("a field a cell");
    let size = GRID.cell_size;
    let low = CELLS.min.map(|cell| cell as f32 * size);
    let high = CELLS.max.map(|cell| (cell + 1) as f32 * size);
    let quarters = |from: f32, to: f32| {
        let steps = ((to - from + 2.0) * 4.0) as i32;
        (0..=steps).map(move |k| from - 1.0 + k as f32 * 0.25)
    };
    let (mut ground, mut holes, mut off) = (0, 0, 0);
    for x in quarters(low[0], high[0]) {
        for z in quarters(low[1], high[1]) {
            let (theirs, ours) = (field.height_at(x, z), heights.height_at(x, z));
            assert_eq!(theirs.map(f32::to_bits), ours.map(f32::to_bits), "at ({x}, {z})");
            let inside = x >= low[0] && z >= low[1] && x < high[0] && z < high[1];
            match (ours, inside) {
                (Some(_), _) => ground += 1,
                (None, true) => holes += 1,
                (None, false) => off += 1,
            }
        }
    }
    assert!(
        ground > 0 && holes > 0 && off > 0,
        "{ground} on the ground, {holes} over the hole, {off} off it"
    );
}
