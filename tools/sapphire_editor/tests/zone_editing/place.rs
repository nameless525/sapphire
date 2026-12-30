//! Placing a prefab as a drag from the browser does (M6 T10), driven as a script drives it, with no window and no
//! GPU: a ray lands on the zone's colliders or its terrain (M6 T13b), or its ground level where it meets neither, on
//! the gizmo's grid, as one step of undo with the placement selected; and "where used" over the shipped content
//! lists every zone naming a prefab.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use sapphire_assets::AssetId;
use sapphire_document::Kind;
use sapphire_editor::commands::{Command, SCRIPT_SUFFIX, Script};
use sapphire_editor::{Editor, Options};
use sapphire_zone::ZoneDocument;
use sapphire_zone::grid::CellCoord;
use sapphire_zone::terrain::{CookedTerrainField, HeightRange, TileFile};

const PREFAB: &str = "2c0ce8b4-10c6-4cdd-b546-4249a9601188";

const ZONE: &str = r#"// Where the placements' tests place.
(
    type: "sapphire::zone::ZoneDocument",
    version: 3,
    data: (
        grid: (cell_size: 16.0),
        placements: [
            (id: "post", prefab: "2c0ce8b4-10c6-4cdd-b546-4249a9601188", at: (0.0, 0.25, 0.0)),
        ],
        colliders: Some("6a1f2e3d-4c5b-4a69-8778-9f0e1d2c3b4a"),
    ),
)
"#;

const COLLIDERS: &str = r#"(
    type: "sapphire::colliders::ColliderDocument",
    version: 1,
    data: (
        colliders: [
            // The ground, its top at 0.25, 20 m a side about the origin.
            (name: "ground", shape: Box(half_extents: (10.0, 0.5, 10.0)), position: (0.0, -0.25, 0.0)),
            // A step, its top at 1.0, from x = 4 to x = 6.
            (name: "step", shape: Box(half_extents: (1.0, 0.5, 1.0)), position: (5.0, 0.5, 0.0)),
            // A wall of the world, from x = 8 to x = 9, its top at 4.25.
            (name: "wall", shape: Box(half_extents: (0.5, 2.0, 2.0)), position: (8.5, 2.25, 0.0)),
            // A roof over the floor from z = 5 to z = 7, its underside at 2.75.
            (name: "roof", shape: Box(half_extents: (1.0, 0.25, 1.0)), position: (0.0, 3.0, 6.0)),
            // A pillar standing free, from y = 1 to 5 at x = 29.5 to 30.5, nothing under its foot.
            (name: "pillar", shape: Box(half_extents: (0.5, 2.0, 0.5)), position: (30.0, 3.0, 0.0)),
            // A crate off the ground, from y = 0 to 2, x = -31.1 to -28.9 and z = 28.9 to 31.1.
            (name: "crate", shape: Box(half_extents: (1.1, 1.0, 1.1)), position: (-30.0, 1.0, 30.0)),
            // A wall no ground stops at.
            (name: "blocker", shape: Box(half_extents: (1.0, 5.0, 1.0)), position: (-5.0, 5.0, 0.0), groups: [CameraBlocker]),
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

const ASSEMBLY: &str = r#"(
    type: "sapphire::pipeline::Assembly",
    version: 1,
    data: (kits: {}, slots: [], surfaces: [], place: []),
)
"#;

fn assembly_meta(id: &str) -> String {
    format!(
        "(\n    type: \"sapphire::assets::AssetMeta\",\n    version: 1,\n    data: (\n        id: \"{id}\",\n        importer: Assembly(()),\n    ),\n)\n"
    )
}

struct TestDir(PathBuf);

impl TestDir {
    fn new(name: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir()
            .join(format!("sapphire_editor_place_{name}_{}_{unique}", std::process::id()));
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

/// A zone with its colliders and a prefab beside it, and an editor on the zone as `--run` starts one.
struct Zone {
    dir: TestDir,
    zone: PathBuf,
    editor: Editor,
}

impl Zone {
    fn new(name: &str) -> Self {
        Self::with_zone(name, ZONE)
    }

    /// [`Self::new`] with the zone's text `zone`.
    fn with_zone(name: &str, zone: &str) -> Self {
        let dir = TestDir::new(name);
        let zone = dir.write("z/place.zone.ron", zone);
        dir.write("z/place.colliders.ron", COLLIDERS);
        dir.write("z/place.colliders.ron.meta", COLLIDERS_META);
        dir.write("z/prefabs/post.assembly.ron", ASSEMBLY);
        dir.write("z/prefabs/post.assembly.ron.meta", &assembly_meta(PREFAB));
        let editor = editor_on(&dir.0, &zone);
        Self { dir, zone, editor }
    }

    #[track_caller]
    fn run(&mut self, commands: &str) {
        let path = self.dir.0.join(format!("twin{SCRIPT_SUFFIX}"));
        fs::write(&path, format!("(version: 1, commands: [{commands}])")).expect("a script");
        let script = Script::read(&path).unwrap_or_else(|error| panic!("{error}"));
        if let Err(error) = self.editor.run_script(&script) {
            panic!("{error}");
        }
    }

    fn value(&self) -> ZoneDocument {
        ZoneDocument::from_ron(self.editor.current().expect("the zone").text()).expect("the zone reads")
    }
}

fn editor_on(dir: &Path, zone: &Path) -> Editor {
    Editor::new(Options {
        file: Some(zone.to_owned()),
        content: Some(dir.join("no cook here")),
        link: Some("127.0.0.1:9".parse().expect("an address")),
        pipeline: None,
        game: None,
    })
}

/// A ray straight down onto `(x, z)`, as a command spells it.
fn down_onto(x: f32, z: f32) -> String {
    format!("from: ({x:?}, 20.0, {z:?}), toward: (0.0, -1.0, 0.0)")
}

#[test]
fn shared_ground_snaps_each_placement_to_the_surface_below_it() {
    let mut zone = Zone::new("snap_group");
    zone.run(&format!(r#"PlaceAtAs(prefab: "{PREFAB}", {}, id: "up")"#, down_onto(5.0, 0.0)));
    zone.run(
        r#"SelectObjects([
        (document: "z/place.zone.ron", path: "placements[0]"),
        (document: "z/place.zone.ron", path: "placements[1]"),
    ]), SetShared(path: "at[1]", value: "5.0"), SnapToGround"#,
    );
    let placements = zone.value().placements;
    for (placement, height) in placements.iter().zip([0.25, 1.0]) {
        assert!((placement.at[1] - height).abs() < 0.001);
    }
    zone.run("Undo");
    assert!(zone.value().placements.iter().all(|placement| placement.at[1] == 5.0));
}

/// A placement lands on the first top a ray meets, its x and z on the grid and its y the top under that: one step,
/// selected, which an undo takes back to the file's bytes.
#[test]
fn a_placement_lands_on_the_ground_the_ray_meets() {
    let mut zone = Zone::new("ground");
    zone.run(&format!(r#"PlaceAtAs(prefab: "{PREFAB}", {}, id: "first")"#, down_onto(1.234, -2.71)));
    let value = zone.value();
    let placed = value.placements.last().expect("placed");
    assert_eq!((placed.id.as_str(), placed.prefab.to_string().as_str()), ("first", PREFAB));
    assert_eq!(placed.at, [1.25, 0.25, -2.7], "on the 0.05 m grid, on the ground's top");
    let selected: Vec<String> =
        zone.editor.selection().iter().map(|object| object.path.to_string()).collect();
    assert_eq!(selected, [r#"placements["first"]"#], "selected alone");
    assert_eq!(zone.editor.current().expect("open").undo_label(), Some("place"));
    // On the step, by a ray aslant: the top it meets.
    zone.run(&format!(
        r#"PlaceAtAs(prefab: "{PREFAB}", from: (5.0, 10.0, -9.5), toward: (0.0, -1.0, 1.0), id: "up")"#
    ));
    // Where it met the step's top, on the grid: no step toward the view.
    assert_eq!(zone.value().placements.last().expect("placed").at, [5.0, 1.0, -0.5], "on the step's top");
    // Through the blocker, which is no ground.
    zone.run(&format!(r#"PlaceAtAs(prefab: "{PREFAB}", {}, id: "under")"#, down_onto(-5.0, 0.0)));
    assert_eq!(zone.value().placements.last().expect("placed").at, [-5.0, 0.25, 0.0]);
    zone.run("Undo, Undo, Undo, Save");
    assert_eq!(fs::read_to_string(&zone.zone).expect("saved"), ZONE, "three undos are the file's bytes");
}

/// A ray into a wall's side lands at its foot, stepped out of it by more than the grid's rounding moves it,
/// however aslant; one under a roof lands on the floor beneath it; a ray that meets a roof's underside, or starts
/// inside a collider, is refused, never left in the air or inside one.
#[test]
fn a_placement_on_a_wall_lands_at_its_foot_and_one_under_a_roof_on_the_floor() {
    let mut zone = Zone::new("wall");
    zone.run(&format!(
        r#"PlaceAtAs(prefab: "{PREFAB}", from: (2.0, 1.25, 0.0), toward: (1.0, 0.0, 0.0), id: "foot")"#
    ));
    // The face is at x = 8: out by 0.05 and half the grid's diagonal is x 7.915, which the grid makes 7.9.
    assert_eq!(zone.value().placements.last().expect("placed").at, [7.9, 0.25, 0.0], "at the wall's foot");
    zone.run(&format!(
        r#"PlaceAtAs(prefab: "{PREFAB}", from: (2.0, 1.25, 0.0), toward: (1.0, 0.0, 0.2), id: "aslant")"#
    ));
    assert_eq!(zone.value().placements.last().expect("placed").at, [7.9, 0.25, 1.2], "aslant, at its foot");
    zone.run(&format!(
        r#"PlaceAtAs(prefab: "{PREFAB}", from: (0.0, 2.0, 2.0), toward: (0.0, -1.0, 2.0), id: "under")"#
    ));
    assert_eq!(
        zone.value().placements.last().expect("placed").at,
        [0.0, 0.25, 5.5],
        "on the floor under the roof"
    );
    let before = zone.editor.current().expect("the zone").text().to_owned();
    let mut refused = |from: &str, toward: &str| {
        let command = format!(r#"PlaceAt(prefab: "{PREFAB}", from: {from}, toward: {toward})"#);
        let why = zone.editor.run(Command::parse(&command).expect("a command")).expect_err("refused");
        assert_eq!(zone.editor.current().expect("the zone").text(), before, "{why}: nothing placed");
        why
    };
    let underside = refused("(0.0, 1.5, 3.0)", "(0.0, 1.0, 2.0)");
    assert!(underside.contains("underside") && underside.contains("aim at a floor"), "{underside}");
    // From inside the ground's slab, which would otherwise cross y = 0 under its top.
    let inside = refused("(1.0, 0.1, 1.0)", "(0.0, -1.0, 0.0)");
    assert!(inside.contains("starts inside"), "{inside}");
}

/// Off a free-standing pillar's side, with nothing under the point (on the grid at x 29.4), a placement lands on
/// the ground level at the wall's foot, where a ray straight down there lands.
#[test]
fn off_a_side_with_nothing_under_it_a_placement_lands_on_the_ground_level_as_a_miss_does() {
    let mut zone = Zone::new("pillar");
    zone.run(&format!(
        r#"PlaceAtAs(prefab: "{PREFAB}", from: (25.0, 3.0, 0.0), toward: (1.0, 0.0, 0.0), id: "graze")"#
    ));
    assert_eq!(
        zone.value().placements.last().expect("placed").at,
        [29.4, 0.0, 0.0],
        "off the side, on y = 0"
    );
    // Straight down there, beside the pillar's face (x 29.5), missing it.
    zone.run(&format!(r#"PlaceAtAs(prefab: "{PREFAB}", {}, id: "miss")"#, down_onto(29.4, 0.0)));
    assert_eq!(
        zone.value().placements.last().expect("placed").at,
        [29.4, 0.0, 0.0],
        "straight down lands alike"
    );
}

const TERRAIN_ID: &str = "9b8c7d6e-5f4a-4b3c-8d2e-1f0a9b8c7d6e";
const LAYERS_ID: &str = "9b8c7d6e-5f4a-4b3c-8d2e-1f0a9b8c7d6f";

/// The zone over a terrain of two by two 16 m cells from the origin (M6 T13b), its tiles written flat at 0 m and a
/// hill of 4 m raised about (16, 16), with a hole cut at (24, 24): the terrain open, the zone current.
fn on_terrain(name: &str) -> Zone {
    let with_terrain = ZONE.replace(
        "        colliders: Some(",
        &format!("        terrain: Some(\"{TERRAIN_ID}\"),\n        colliders: Some("),
    );
    assert_ne!(with_terrain, ZONE);
    let mut zone = Zone::with_zone(name, &with_terrain);
    let terrain = zone.dir.write(
        "z/place.terrain.ron",
        &format!(
            r#"(type: "sapphire::zone::TerrainDocument", version: 1, data: (spacing: 1.0, heights: (min: 0.0, max: 65.535), layers: "{LAYERS_ID}", cells: (min: (0, 0), max: (1, 1)), tiles: []))"#
        ),
    );
    let layers = zone.dir.write(
        "z/place.terrainlayers.ron",
        r#"(type: "sapphire::zone::TerrainLayersDocument", version: 1, data: (layers: [(name: "grass", albedo: "9b8c7d6e-5f4a-4b3c-8d2e-1f0a9b8c7d70", normal: "9b8c7d6e-5f4a-4b3c-8d2e-1f0a9b8c7d71", tiling: 4.0)]))"#,
    );
    for (path, id) in [(&terrain, TERRAIN_ID), (&layers, LAYERS_ID)] {
        let sidecar = sapphire_document::identity::sidecar_text(AssetId::from_text(id), None);
        fs::write(sapphire_document::identity::sidecar_path(path), sidecar).expect("its sidecar");
    }
    zone.editor.documents_mut().rescan().expect("a look");
    zone.run(
        r#"Open("z/place.terrain.ron"), TerrainTiles(height: 0.0, layer: 0), TerrainEdit(edit: Raise(4.0), centre: (16.0, 16.0), radius: 10.0, strength: 1.0, falloff: 1.0), TerrainEdit(edit: Hole(true), centre: (24.0, 24.0), radius: 2.0, strength: 1.0, falloff: 0.0), Open("z/place.zone.ron")"#,
    );
    zone
}

/// The terrain's heights as the editor holds its tiles: the field a cook makes of them.
fn field_of(editor: &Editor) -> CookedTerrainField {
    let documents = editor.documents();
    let mut tiles: Vec<(CellCoord, TileFile)> = documents
        .ids()
        .filter_map(|id| {
            let name = documents.path(id)?.file_name()?.to_str()?.to_owned();
            let parts: Vec<&str> = name.strip_suffix(".tile")?.split('.').collect();
            let cell = CellCoord { x: parts[1].parse().ok()?, z: parts[2].parse().ok()? };
            Some((cell, TileFile::read(documents.binary(id)?.bytes()).expect("a tile")))
        })
        .collect();
    tiles.sort_unstable_by_key(|(cell, _)| *cell);
    assert_eq!(tiles.len(), 4, "a tile a cell");
    let range = HeightRange { min: 0.0, max: 65.535 };
    CookedTerrainField::of_tiles(tiles[0].1.side, range, tiles.iter().map(|(cell, tile)| (*cell, tile)))
}

/// Tiles no one has opened are read from their files, and again once those change (a generator run again, another
/// branch checked out): a drop lands on the ground as it is, not as it was when first read.
#[test]
fn a_drop_lands_on_unopened_tiles_as_their_files_are_now() {
    let mut zone = on_terrain("tiles_on_disk");
    zone.run("SaveAll");
    zone.editor = editor_on(&zone.dir.0, &zone.zone);
    let height = |zone: &mut Zone, id: &str| {
        zone.run(&format!(r#"PlaceAtAs(prefab: "{PREFAB}", {}, id: "{id}")"#, down_onto(17.0, 15.5)));
        zone.value().placements.last().expect("placed").at[1]
    };
    let before = height(&mut zone, "before");
    let mut raised = 0;
    for file in fs::read_dir(zone.dir.0.join("z")).expect("the zone's folder") {
        let path = file.expect("a file").path();
        if path.extension().is_some_and(|extension| extension == "tile") {
            let mut tile = TileFile::read(&fs::read(&path).expect("its bytes")).expect("a tile");
            tile.heights.iter_mut().for_each(|height| *height += 1000);
            fs::write(&path, tile.to_bytes()).expect("the tile, a metre up");
            raised += 1;
        }
    }
    assert_eq!(raised, 4, "a tile a cell");
    zone.editor.poll(10.0);
    let after = height(&mut zone, "after");
    assert!((after - before - 1.0).abs() < 1e-3, "a metre up: {before}, then {after}");
}

/// Tiles on disk all written again at another size are the ground from then on, rather than each refused as another
/// size than the ones read before; one alone at another size is still refused.
#[test]
fn a_drop_lands_on_unopened_tiles_written_again_at_another_size() {
    let mut zone = on_terrain("tiles_resized");
    zone.run("SaveAll");
    zone.editor = editor_on(&zone.dir.0, &zone.zone);
    let drop = |id: &str| format!(r#"PlaceAtAs(prefab: "{PREFAB}", {}, id: "{id}")"#, down_onto(17.0, 15.5));
    zone.run(&drop("before"));
    let mut tiles: Vec<PathBuf> = (fs::read_dir(zone.dir.0.join("z")).expect("the zone's folder"))
        .map(|file| file.expect("a file").path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "tile"))
        .collect();
    tiles.sort_unstable();
    assert_eq!(tiles.len(), 4, "a tile a cell");
    let resize = |path: &PathBuf| {
        let old = TileFile::read(&fs::read(path).expect("its bytes")).expect("a tile");
        let samples = (old.side * 2 - 1).pow(2) as usize;
        let tile = TileFile {
            side: old.side * 2 - 1,
            control: vec![old.control[0]; samples],
            tint: vec![old.tint[0]; samples],
            heights: vec![2000; samples],
            cover: vec![old.cover[0]; samples],
        };
        fs::write(path, tile.to_bytes()).expect("the tile, twice the size");
    };
    resize(&tiles[0]);
    zone.editor.poll(10.0);
    let refused = zone.editor.run(Command::parse(&drop("half")).expect("a command")).expect_err("refused");
    assert!(refused.contains("another size than the others"), "{refused}");
    tiles[1..].iter().for_each(resize);
    zone.editor.poll(20.0);
    zone.run(&drop("after"));
    let at = zone.value().placements.last().expect("placed").at;
    assert!((at[1] - 2.0).abs() < 1e-3, "on the flat two metres up: {at:?}");
}

/// In a zone with a terrain (M6 T13b), a drop that meets it lands on its surface, as the editor holds its tiles, to
/// within a millimetre: straight down or at a slant, on the grid; the snap to ground stands a placement lifted over
/// it back on it; off the terrain the ground level still takes one, and over a hole in it a drop is refused.
#[test]
fn in_a_zone_with_a_terrain_a_drop_or_a_snap_lands_on_its_surface() {
    let mut zone = on_terrain("terrain");
    let field = field_of(&zone.editor);
    let on_surface = |at: [f32; 3], why: &str| {
        let height =
            field.height_at(at[0], at[2]).unwrap_or_else(|| panic!("{why}: {at:?} is on the terrain"));
        assert!((at[1] - height).abs() < 1e-3, "{why}: {at:?} is within 1 mm of the surface's {height}");
        height
    };
    zone.run(&format!(r#"PlaceAtAs(prefab: "{PREFAB}", {}, id: "hill")"#, down_onto(17.0, 15.5)));
    let placed = zone.value().placements.last().expect("placed").at;
    assert_eq!((placed[0], placed[2]), (17.0, 15.5), "where it was dropped");
    assert!(on_surface(placed, "straight down") > 3.0, "on the hill's top, not the zone's level");

    // At a slant, over the hill's flank: it lands where the ray first meets the surface, on the grid.
    let toward = sapphire_math::Vec3::new(1.0, -1.2, 0.9).normalize();
    zone.run(&format!(
        r#"PlaceAtAs(prefab: "{PREFAB}", from: (2.0, 14.0, 3.0), toward: ({:?}, {:?}, {:?}), id: "flank")"#,
        toward.x, toward.y, toward.z
    ));
    let flank = zone.value().placements.last().expect("placed").at;
    on_surface(flank, "at a slant");
    let grid = |value: f32| ((value / 0.05).round() * 0.05 - value).abs() < 1e-4;
    assert!(grid(flank[0]) && grid(flank[2]), "on the grid: {flank:?}");

    // Lifted, and snapped back down.
    zone.run(r#"SetProperty(path: "placements[\"hill\"].at[1]", value: "30.0"), SelectObjects([(document: "z/place.zone.ron", path: "placements[\"hill\"]")]), SnapToGround"#);
    let snapped = zone.value().placements.iter().find(|placement| placement.id == "hill").expect("there").at;
    on_surface(snapped, "snapped");
    assert!((snapped[1] - placed[1]).abs() < 1e-4, "snapped to where it was dropped: {snapped:?}");

    // Down the hole at a slant, toward its side: refused as a drop straight down it is, never on its rim.
    let before = zone.editor.current().expect("the zone").text().to_owned();
    let toward = sapphire_math::Vec3::new(1.0, -2.5, 0.0).normalize();
    let command = Command::parse(&format!(
        r#"PlaceAt(prefab: "{PREFAB}", from: (20.0, 10.0, 24.0), toward: ({:?}, {:?}, {:?}))"#,
        toward.x, toward.y, toward.z
    ));
    let why = zone.editor.run(command.expect("a command")).expect_err("down the hole");
    assert!(why.contains("hole"), "{why}");
    assert_eq!(zone.editor.current().expect("the zone").text(), before, "nothing placed");

    // Off the terrain, the zone's level (y = 0) still takes a drop; over the hole a drop is refused.
    zone.run(&format!(r#"PlaceAtAs(prefab: "{PREFAB}", {}, id: "off")"#, down_onto(-20.0, -20.0)));
    assert_eq!(zone.value().placements.last().expect("placed").at, [-20.0, 0.0, -20.0]);
    let before = zone.editor.current().expect("the zone").text().to_owned();
    let command = Command::parse(&format!(r#"PlaceAt(prefab: "{PREFAB}", {})"#, down_onto(24.0, 24.0)));
    let why = zone.editor.run(command.expect("a command")).expect_err("over the hole");
    assert!(why.contains("hole"), "{why}");
    assert_eq!(zone.editor.current().expect("the zone").text(), before, "nothing placed");
}

/// A ray that meets no collider lands where it crosses y = 0, unless the grid puts that inside a collider's
/// footprint: past the crate's edge at x -28.8, a 0.5 m grid makes it -29.0, inside.
#[test]
fn on_the_grid_a_ground_level_landing_inside_a_collider_is_refused() {
    let mut zone = Zone::new("footprint");
    zone.run("Snap(grid: 0.5, yaw: 1.0)");
    let before = zone.editor.current().expect("the zone").text().to_owned();
    let command =
        format!(r#"PlaceAt(prefab: "{PREFAB}", from: (-28.8, 5.0, 30.0), toward: (0.0, -1.0, 0.0))"#);
    let why = zone.editor.run(Command::parse(&command).expect("a command")).expect_err("refused");
    assert!(why.contains("on the ground level (y = 0) is inside"), "{why}");
    assert_eq!(zone.editor.current().expect("the zone").text(), before, "nothing placed");
    // Beside it, off the crate, it lands.
    zone.run(&format!(
        r#"PlaceAtAs(prefab: "{PREFAB}", from: (-28.4, 5.0, 30.0), toward: (0.0, -1.0, 0.0), id: "beside")"#
    ));
    assert_eq!(zone.value().placements.last().expect("placed").at, [-28.5, 0.0, 30.0], "on y = 0");
}

/// Off the colliders, a placement lands where the ray crosses the zone's ground level; a ray that crosses neither
/// is refused, and so is a prefab no assembly under the roots is, or an ID the zone has.
#[test]
fn off_the_colliders_a_placement_lands_on_the_ground_level_or_is_refused() {
    let mut zone = Zone::new("level");
    zone.run(&format!(r#"PlaceAtAs(prefab: "{PREFAB}", {}, id: "far")"#, down_onto(30.0, 30.0)));
    assert_eq!(zone.value().placements.last().expect("placed").at, [30.0, 0.0, 30.0], "on y = 0");
    let before = zone.editor.current().expect("the zone").text().to_owned();
    let mut refused = |command: String| {
        let why = zone.editor.run(Command::parse(&command).expect("a command")).expect_err("refused");
        assert_eq!(zone.editor.current().expect("the zone").text(), before, "{why}: nothing changed");
        why
    };
    let up =
        refused(format!(r#"PlaceAt(prefab: "{PREFAB}", from: (30.0, 2.0, 30.0), toward: (0.0, 1.0, 0.0))"#));
    assert!(up.contains("meets neither"), "{up}");
    let nothing =
        refused(format!(r#"PlaceAt(prefab: "{PREFAB}", from: (1.0, 2.0, 3.0), toward: (0.0, 0.0, 0.0))"#));
    assert!(nothing.contains("point somewhere"), "{nothing}");
    let stranger = "6a1f2e3d-4c5b-4a69-8778-9f0e1d2c3b4a";
    let colliders = refused(format!(r#"PlaceAt(prefab: "{stranger}", {})"#, down_onto(1.0, 1.0)));
    assert!(colliders.contains("no assembly"), "{colliders}");
    let taken = refused(format!(r#"PlaceAtAs(prefab: "{PREFAB}", {}, id: "post")"#, down_onto(1.0, 1.0)));
    assert!(taken.contains("post"), "{taken}");
}

/// A session's placement is recorded with the ID it drew, and a replay of the recording makes the same bytes.
#[test]
fn a_recorded_placement_replays_to_the_same_bytes() {
    let mut zone = Zone::new("recorded");
    let script = zone.dir.0.join(format!("session{SCRIPT_SUFFIX}"));
    zone.editor.record_to(script.clone());
    zone.run(&format!(r#"PlaceAt(prefab: "{PREFAB}", {}), Save"#, down_onto(2.0, 2.0)));
    let placed = zone.value().placements.last().expect("placed").clone();
    assert_eq!(placed.id.len(), 8, "an ID drawn: {}", placed.id);
    let kept = zone.editor.recorded().expect("recording").clone();
    let names: Vec<_> = kept.commands.iter().map(Command::name).collect();
    assert_eq!(names, ["Open", "PlaceAtAs", "Save"], "{kept:?}");
    let saved = fs::read_to_string(&zone.zone).expect("saved");
    assert_ne!(saved, ZONE);
    drop(zone.editor);

    fs::write(&zone.zone, ZONE).expect("the zone as it was");
    let mut replay = editor_on(&zone.dir.0, &zone.zone);
    replay.run_script(&Script::read(&script).expect("the recording reads")).expect("replays");
    assert_eq!(fs::read_to_string(&zone.zone).expect("saved"), saved, "the same placement, ID and all");
}

#[test]
fn where_used_rechecks_an_externally_published_index() {
    use sapphire_editor::browse::INDEX_VERSION;
    use serde_json::json;

    let dir = TestDir::new("external_index");
    let path = dir.write("user.colliders.ron", COLLIDERS);
    let mut editor = editor_on(&dir.0, &path);
    let by = editor.current().expect("open").id();
    let requested = PREFAB.parse().expect("an ID");
    let query = Command::WhereUsed(requested);
    editor.run(query.clone()).expect("no index yet");
    assert!(editor.where_used().expect("listed").missing_index.is_some());
    let published = json!({
        "version": INDEX_VERSION,
        "assets": { (PREFAB): { "kind": "texture", "pack": "a", "source": "a", "output": "a", "used_by": [by] } }
    });
    let index = dir.write("loose/no cook here/index.json", &published.to_string());
    editor.run(query.clone()).expect("published");
    let listed = editor.where_used().expect("listed");
    assert!(listed.missing_index.is_none(), "{:?}", listed.missing_index);
    assert_eq!(listed.users.len(), 1);
    assert_eq!(listed.users[0].path, path);
    let empty = json!({ "version": INDEX_VERSION, "assets": {} });
    fs::write(&index, empty.to_string()).expect("removed use");
    editor.run(query.clone()).expect("new index");
    let listed = editor.where_used().expect("listed");
    assert!(listed.missing_index.is_none(), "{:?}", listed.missing_index);
    assert!(listed.users.is_empty());
    fs::write(&index, "{").expect("incomplete");
    editor.run(query).expect("sources only");
    assert!(editor.where_used().expect("listed").missing_index.is_some());
    assert!(editor.thumbnails().index().is_none());
}

/// "Where used" over the shipped content lists every zone that names each prefab a zone places, whatever else it
/// lists, and never the prefab's own file.
#[test]
fn where_used_lists_every_zone_naming_a_prefab() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).expect("the workspace").to_owned();
    let content = root.join("content");
    let zones: Vec<(PathBuf, ZoneDocument)> = walk(&content)
        .into_iter()
        .filter(|path| Kind::of(path) == Some(Kind::Zone))
        .map(|path| {
            let zone = ZoneDocument::from_ron(&fs::read_to_string(&path).expect("reads")).expect("a zone");
            (path, zone)
        })
        .collect();
    assert!(zones.len() >= 4, "the shipped zones: {}", zones.len());
    let prefabs: BTreeSet<AssetId> =
        zones.iter().flat_map(|(_, zone)| zone.placements.iter().map(|placement| placement.prefab)).collect();
    assert!(prefabs.len() >= 12, "the prefabs the zones place: {}", prefabs.len());
    let mut editor = Editor::new(Options {
        file: Some(zones[0].0.clone()),
        content: None,
        link: Some("127.0.0.1:9".parse().expect("an address")),
        pipeline: None,
        game: None,
    });
    for prefab in prefabs {
        editor.run(Command::WhereUsed(prefab)).expect("lists");
        let listed = editor.where_used().expect("listed");
        assert_eq!(listed.id, prefab);
        let listed: BTreeSet<PathBuf> =
            listed.users.iter().filter(|user| user.names).map(|user| canonical(&user.path)).collect();
        for (path, zone) in &zones {
            let names = zone.placements.iter().any(|placement| placement.prefab == prefab);
            assert_eq!(listed.contains(&canonical(path)), names, "{prefab} in {}", path.display());
        }
    }
}

fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_owned())
}

/// Every file under `dir`, hidden ones passed over.
fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir).expect("a folder") {
        let path = entry.expect("an entry").path();
        if path.file_name().is_some_and(|name| name.to_string_lossy().starts_with('.')) {
            continue;
        }
        if path.is_dir() {
            files.extend(walk(&path));
        } else {
            files.push(path);
        }
    }
    files
}
