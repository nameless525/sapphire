//! Terrain through a whole cook (M6 W12a): the test terrain in a zone on both cooks, its halves, its seams, its
//! keys and its refusals. The formats' own checks are `sapphire_zone::terrain`'s tests.

use std::error::Error;

use sapphire_assets::AssetKind;
use sapphire_zone::ArchivedZone;
use sapphire_zone::grid::{CellCoord, Grid};
use sapphire_zone::terrain::{CellRange, Control, TerrainLayers, TerrainTile, TileFile};

use super::clip_tests::{Tree, by_id};
use super::*;
use crate::terrain::{self, Generated};
use crate::test_util::read_aligned;

const ZONE: AssetId = AssetId::from_bytes([0x71; 16]);

/// The test terrain's cells: two by two of 16 m.
const CELLS: CellRange = CellRange { min: [0, 0], max: [1, 1] };
const GRID: Grid = Grid { cell_size: 16.0 };

fn generated() -> Vec<Generated> {
    terrain::generate("hills", GRID, CELLS).unwrap()
}

fn id_of(files: &[Generated], suffix: &str) -> AssetId {
    files.iter().find(|file| file.path.ends_with(suffix)).expect("generated").sidecar.0
}

/// A tree with the test terrain under `ground/` and a zone of 16 m cells naming it, with `data` besides.
fn terrain_tree(name: &str, data: &str, edit: impl FnOnce(&mut Vec<Generated>)) -> (Tree, Vec<Generated>) {
    let tree = Tree::new(name);
    let mut files = generated();
    edit(&mut files);
    terrain::write(&tree.content().join("ground"), &files).unwrap();
    let text = format!(
        r##"(type: "sapphire::zone::ZoneDocument", version: 2, data: (grid: (cell_size: 16.0), terrain: Some("{}"), {data}))"##,
        id_of(&files, ".terrain.ron")
    );
    let path = tree.write("town.zone.ron", text.as_bytes());
    tree.sidecar(&path, ZONE, ImportSettings::Zone(zone::ZoneSettings::default()));
    (tree, files)
}

fn cook_on(tree: &Tree, cook: Cook, out: &str, workers: usize) -> Result<CookReport, CookError> {
    let cache = tree.dir.path().join(format!("cache-{out}"));
    let options = CookOptions { cook, cache: Some(&cache), locked: true, editor: false };
    cook_dir_on(&tree.content(), &tree.dir.path().join(out), &options, workers)
}

fn tile_of(x: i32, z: i32) -> AssetId {
    zone::terrain::tile_id(ZONE, CellCoord { x, z })
}

/// An error and everything under it, as one line.
fn chain(error: &CookError) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(next) = source {
        text = format!("{text}: {next}");
        source = next.source();
    }
    text
}

#[test]
fn the_test_terrain_cooks_in_a_zone_on_both_cooks_with_one_simulation() {
    let (tree, files) = terrain_tree("terrain-both", "", |_| {});
    let desktop = cook_on(&tree, Cook::Desktop, "desktop", 4).unwrap();
    let mobile = cook_on(&tree, Cook::Mobile, "mobile", 4).unwrap();
    let layers = id_of(&files, ".terrainlayers.ron");

    let zones = [read_aligned(&by_id(&desktop, ZONE).output), read_aligned(&by_id(&mobile, ZONE).output)];
    let [on_desktop, on_mobile] = zones.each_ref().map(|bytes| Zone::read(bytes).unwrap());
    // The simulation's half is the same values, so the same bytes, from either cook.
    let simulation = |zone: &ArchivedZone| {
        sapphire_serialize::rkyv::deserialize::<
            sapphire_zone::ZoneSimulation,
            sapphire_serialize::rkyv::rancor::Error,
        >(&zone.simulation)
        .unwrap()
    };
    let (sim_desktop, sim_mobile) = (simulation(on_desktop), simulation(on_mobile));
    assert_eq!(sim_desktop, sim_mobile);
    // And the field's own bytes, as each cook's file holds them: every cell's heights and holes.
    let field_bytes = |zone: &ArchivedZone| {
        let field = zone.simulation.terrain.as_ref().expect("terrain");
        let mut bytes = Vec::new();
        for cell in field.cells.iter() {
            bytes.extend(cell.heights.iter().flat_map(|value| value.to_native().to_le_bytes()));
            bytes.extend(cell.holes.iter().flat_map(|value| value.to_native().to_le_bytes()));
        }
        bytes
    };
    assert_eq!(field_bytes(on_desktop), field_bytes(on_mobile));
    let digest = |zone: &ArchivedZone| zone.simulation_digest(|_| None).unwrap();
    assert_eq!(digest(on_desktop), digest(on_mobile));
    let field = on_desktop.simulation.terrain.as_ref().expect("the zone has terrain");
    assert_eq!((field.spacing.to_native(), field.side.to_native()), (1.0, 17));
    assert_eq!(field.cells.len(), 4);
    let holes: usize = (field.cells.iter())
        .map(|cell| {
            (0..16)
                .flat_map(|j| (0..16).map(move |i| (i, j)))
                .filter(|&(i, j)| cell.is_hole(17, i, j))
                .count()
        })
        .sum();
    assert_eq!(holes, 6, "the generator's hole, in the simulation");

    // The presentation's tiles, at each cook's spacing, meet at every seam.
    for (report, zone, spacing, side) in [(&desktop, on_desktop, 1.0, 17), (&mobile, on_mobile, 2.0, 9)] {
        let terrain = zone.presentation.terrain.as_ref().expect("the zone has terrain");
        assert_eq!((terrain.spacing.to_native(), terrain.side.to_native()), (spacing, side));
        assert_eq!(terrain.layers, layers);
        let mut read: BTreeMap<(i32, i32), Vec<u16>> = BTreeMap::new();
        for x in 0..2 {
            for z in 0..2 {
                let asset = by_id(report, tile_of(x, z));
                assert!(
                    asset.output.ends_with(format!("town.terrain.{x}.{z}.sterrain")),
                    "{}",
                    asset.output.display()
                );
                let bytes = read_aligned(&asset.output);
                assert_eq!(AssetKind::TerrainTile.references(&bytes).unwrap(), []);
                let tile = TerrainTile::read(&bytes).unwrap();
                assert_eq!((tile.side.to_native(), tile.spacing.to_native()), (side, spacing));
                read.insert((x, z), tile.heights.iter().map(|value| value.to_native()).collect());
            }
        }
        let at = |cell: (i32, i32), i: u32, j: u32| read[&cell][(j * side + i) as usize];
        for k in 0..side {
            assert_eq!(at((0, 0), side - 1, k), at((1, 0), 0, k), "+X seam at {k}");
            assert_eq!(at((0, 1), side - 1, k), at((1, 1), 0, k));
            assert_eq!(at((0, 0), k, side - 1), at((0, 1), k, 0), "+Z seam at {k}");
            assert_eq!(at((1, 0), k, side - 1), at((1, 1), k, 0));
        }
        // A phone keeps every second sample of the simulation's own heights.
        let cell = field.cell(CellCoord { x: 1, z: 1 }).unwrap();
        for j in 0..side {
            for i in 0..side {
                let step = 16 / (side - 1);
                let source = cell.heights[(j * step * 17 + i * step) as usize].to_native();
                assert_eq!(at((1, 1), i, j), source);
            }
        }
        let mut tiles: Vec<AssetId> = (0..2).flat_map(|x| (0..2).map(move |z| tile_of(x, z))).collect();
        tiles.push(layers);
        assert!(tiles.iter().all(|id| zone.presentation_references().contains(id)));
        assert!(zone.references().is_empty(), "the simulation loads none of it: its field is inline");

        let table = read_aligned(&by_id(report, layers).output);
        assert!(by_id(report, layers).output.ends_with("hills.sterrainlayers"));
        // The table holds its layers' textures whole (M6 W13b): what it loads is its material alone.
        let material = id_of(&files, ".ground.material.ron");
        assert_eq!(AssetKind::TerrainLayers.references(&table).unwrap(), [material]);
        assert_eq!(TerrainLayers::read(&table).unwrap().low.as_slice(), [0, 1, 2, 3, 1]);
    }
}

#[test]
fn split_layer_textures_are_assembled_once_on_a_miss_and_never_on_a_hit() {
    let png = |red| {
        let mut bytes = io::Cursor::new(Vec::new());
        ::image::RgbaImage::from_pixel(256, 256, ::image::Rgba([red, 40, 160, 255]))
            .write_to(&mut bytes, ::image::ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    };
    let (tree, files) = terrain_tree("terrain-layer-cache", "", |files| {
        for file in files.iter_mut().filter(|file| file.path.ends_with("_albedo.png")) {
            file.bytes = png(75);
        }
    });
    let table = id_of(&files, ".terrainlayers.ron");
    let albedo = files.iter().find(|file| file.path.ends_with("_albedo.png")).unwrap();
    let run = |assemblies, status| {
        LAYER_ASSEMBLIES.set(0);
        let report = cook_on(&tree, Cook::Desktop, "desktop", 1).unwrap();
        assert_eq!(LAYER_ASSEMBLIES.get(), assemblies);
        let level = by_id(&report, TextureLevel::id(albedo.sidecar.0, 0));
        let layers = by_id(&report, table);
        assert_eq!(layers.status, status);
        (level.key, layers.key, layers.output_hash)
    };
    let cold = run(1, CookStatus::Cooked);
    assert_eq!(cold, run(0, CookStatus::UpToDate));
    tree.write_at(&tree.content().join("ground").join(&albedo.path), &png(240));
    let edited = run(1, CookStatus::Cooked);
    assert_ne!(cold.0, edited.0);
    assert_ne!(cold.1, edited.1);
    assert_ne!(cold.2, edited.2);
}

#[test]
fn the_terrain_cook_is_the_same_bytes_twice_and_on_one_and_eight_threads() {
    let cook = |name: &str, on: Cook, workers: usize| {
        let (tree, _) = terrain_tree(name, "", |_| {});
        let report = cook_on(&tree, on, "out", workers).unwrap();
        let mut assets: Vec<(AssetId, Vec<u8>)> =
            report.assets.iter().map(|asset| (asset.id, fs::read(&asset.output).unwrap())).collect();
        assets.sort_unstable_by_key(|(id, _)| *id);
        assets
    };
    // The mobile cook too: the halving runs only there.
    for (on, label) in [(Cook::Desktop, "desktop"), (Cook::Mobile, "mobile")] {
        let serial = cook(&format!("terrain-serial-{label}"), on, 1);
        assert!(serial.iter().any(|(id, _)| *id == tile_of(1, 1)));
        assert_eq!(serial, cook(&format!("terrain-serial-again-{label}"), on, 1), "{label}");
        assert_eq!(serial, cook(&format!("terrain-eight-{label}"), on, 8), "{label}");
    }
}

/// The test terrain's tiles made anew by `sapphire_zone::terrain::edit` (M6 W14): each flat at 4 m on layer 1, then a
/// 3 m raise and a hole about the four cells' shared corner, (16, 16), each stroke's writes laid on every tile it
/// touched. No hand-written tile.
fn written_and_edited(files: &mut [Generated]) {
    use sapphire_zone::terrain::edit::{self, Brush, Edit};
    let terrain = files.iter().find(|file| file.path.ends_with(".terrain.ron")).unwrap();
    let document =
        sapphire_zone::TerrainDocument::from_ron(std::str::from_utf8(&terrain.bytes).unwrap()).unwrap();
    let mut tiles: BTreeMap<CellCoord, TileFile> = BTreeMap::new();
    for cell in CELLS.iter() {
        let bytes = edit::new_tile(GRID, document.heights, 4.0, 1).unwrap();
        tiles.insert(cell, TileFile::read(&bytes).unwrap());
    }
    let corner = [16.0, 16.0];
    let strokes = [
        (Edit::Raise(3.0), Brush { centre: corner, radius: 6.0, strength: 1.0, falloff: 0.5 }),
        (Edit::Hole(true), Brush { centre: corner, radius: 1.5, strength: 1.0, falloff: 0.0 }),
    ];
    for (edit, brush) in strokes {
        for (cell, writes) in edit::stroke(&tiles, document.heights, edit, &brush).unwrap() {
            let mut bytes = tiles[&cell].to_bytes();
            edit::apply(&mut bytes, &writes);
            tiles.insert(cell, TileFile::read(&bytes).unwrap());
        }
    }
    for (cell, tile) in tiles {
        let name = format!("hills.{}.{}.tile", cell.x, cell.z);
        files.iter_mut().find(|file| file.path.ends_with(&name)).unwrap().bytes = tile.to_bytes();
    }
}

/// A terrain whose tiles the edits wrote and edited cooks, the same bytes twice, its field holding the raise and
/// the hole where they were stroked, in all four cells about the corner (M6 W14).
#[test]
fn a_terrain_written_and_edited_by_its_edits_cooks_the_same_twice() {
    let cook = |name: &str| {
        let (tree, _) = terrain_tree(name, "", |files| written_and_edited(files));
        let report = cook_on(&tree, Cook::Desktop, "out", 4).unwrap();
        let zone = read_aligned(&by_id(&report, ZONE).output);
        let mut assets: Vec<(AssetId, Vec<u8>)> =
            report.assets.iter().map(|asset| (asset.id, fs::read(&asset.output).unwrap())).collect();
        assets.sort_unstable_by_key(|(id, _)| *id);
        (zone, assets)
    };
    let (zone, first) = cook("terrain-edited");
    assert_eq!(first, cook("terrain-edited-again").1, "the same bytes twice");
    let zone = Zone::read(&zone).unwrap();
    let field = zone.simulation.terrain.as_ref().expect("terrain");
    for at in [15.5, 16.5] {
        assert_eq!(field.height_at(at, at), None, "the squares at the corner are a hole");
    }
    let near = field.height_at(14.5, 14.5).expect("ground");
    assert!((near - 7.0).abs() < 0.01, "raised 3 m from 4 m at full weight: {near}");
    assert!((field.height_at(2.0, 2.0).unwrap() - 4.0).abs() < 0.01, "flat where no stroke reached");
    let holes: Vec<[i32; 2]> = field
        .cells
        .iter()
        .filter(|cell| (0..16).any(|j| (0..16).any(|i| cell.is_hole(17, i, j))))
        .map(|cell| cell.coord())
        .collect();
    assert_eq!(holes, [[0, 0], [0, 1], [1, 0], [1, 1]], "the hole is in each cell about the corner");
}

/// The bytes a field of `x` by `z` cells of 64 m takes archived, as it rides inline in a zone's simulation half.
fn field_bytes(x: i32, z: i32) -> usize {
    use sapphire_zone::terrain::{CookedFieldCell, CookedTerrainField, hole_words};
    let side = 65;
    let cells = (0..x)
        .flat_map(|cx| (0..z).map(move |cz| [cx, cz]))
        .map(|coord| CookedFieldCell { coord, heights: vec![0; 65 * 65], holes: vec![0; hole_words(side)] })
        .collect();
    let field = CookedTerrainField { spacing: 1.0, side, height_min: 0.0, height_max: 64.0, cells };
    sapphire_serialize::rkyv::to_bytes::<sapphire_serialize::rkyv::rancor::Error>(&field).unwrap().len()
}

#[test]
fn a_zone_whose_simulation_passes_half_the_phones_zones_pool_is_refused_by_its_cells() {
    use sapphire_assets::AssetBudgets;
    let pool = AssetBudgets::MOBILE.resident[AssetKind::Zone.index()];
    assert_eq!(pool, 16 << 20, "the zones' pool on a phone");
    assert_eq!(pool, AssetBudgets::DESKTOP.resident[AssetKind::Zone.index()], "the desktops' too");
    let budget = zone::terrain::SIMULATION_BUDGET;
    assert_eq!(budget, 8 << 20, "half the pool, so a zone change holds two zones");
    zone::terrain::hold_to(8 << 20, budget).unwrap();
    let error = zone::terrain::hold_to((8 << 20) + 1, budget).unwrap_err().to_string();
    assert!(
        error.contains("`cells`") && error.contains("8388609 bytes") && error.contains("8388608"),
        "{error}"
    );
    // A 64 m cell is 8,962 bytes of field: about 930 such cells fit, a square of 30 (1,920 m a side).
    let cell = 65 * 65 * 2 + sapphire_zone::terrain::hole_words(65) * 4;
    assert_eq!(cell, 8_962);
    assert!(30 * 30 * cell < 8 << 20 && 31 * 31 * cell > 8 << 20);
    // A thousand cells are refused by their field alone, as the cook archives it.
    let thousand = field_bytes(40, 25);
    assert!(thousand > 1_000 * cell, "{thousand}");
    assert!(zone::terrain::hold_to(thousand, budget).is_err());
}

/// W1's nature zone, 2,048 by 1,280 m in 64 m cells, fits: its field, as the cook archives it, leaves room for
/// the rest of its simulation half.
#[test]
fn the_nature_zones_terrain_fits_its_simulation_half() {
    let (x, z) = (2048 / 64, 1280 / 64);
    assert_eq!(x * z, 640);
    let field = field_bytes(x, z);
    assert!(field > 640 * 8_962 && field < 6 << 20, "{field}");
    zone::terrain::hold_to(field, zone::terrain::SIMULATION_BUDGET).unwrap();
}

#[test]
fn a_saved_tile_recooks_its_cell_and_the_zone_alone() {
    let (tree, files) = terrain_tree("terrain-save", "", |_| {});
    cook_on(&tree, Cook::Desktop, "out", 1).unwrap();
    let path = tree
        .content()
        .join("ground")
        .join(&files.iter().find(|file| file.path.ends_with("hills.1.0.tile")).unwrap().path);
    let mut tile = TileFile::read(&fs::read(&path).unwrap()).unwrap();
    tile.tint[40] = [10, 20, 30, 255];
    fs::write(&path, tile.to_bytes()).unwrap();
    let report = cook_on(&tree, Cook::Desktop, "out", 1).unwrap();
    let cooked: Vec<AssetId> = report
        .assets
        .iter()
        .filter(|asset| asset.status == CookStatus::Cooked)
        .map(|asset| asset.id)
        .collect();
    let mut expected = vec![ZONE, tile_of(1, 0)];
    expected.sort_unstable();
    let mut cooked = cooked;
    cooked.sort_unstable();
    assert_eq!(cooked, expected);
}

/// A tile carries the mesh its entry names to stand in for it, so naming one recooks that tile alone (M6 W13a).
#[test]
fn a_tiles_new_stand_in_recooks_its_tile_and_no_other() {
    let (tree, files) = terrain_tree("terrain-stand-in", "", |_| {});
    cook_on(&tree, Cook::Desktop, "out", 1).unwrap();
    let document = files.iter().find(|file| file.path.ends_with(".terrain.ron")).unwrap();
    let path = tree.content().join("ground").join(&document.path);
    let mut terrain = terrain::read_document(&fs::read(&path).unwrap()).unwrap();
    let entry = terrain.tiles.iter_mut().find(|entry| entry.cell == [1, 0]).unwrap();
    entry.stand_in = Some(AssetId::from_bytes([0x5a; 16]));
    fs::write(&path, sapphire_serialize::to_ron(&terrain).unwrap()).unwrap();
    let report = cook_on(&tree, Cook::Desktop, "out", 1).unwrap();
    let tiles: Vec<AssetId> = (0..2).flat_map(|x| (0..2).map(move |z| tile_of(x, z))).collect();
    let recooked: Vec<AssetId> = (report.assets.iter())
        .filter(|asset| asset.status == CookStatus::Cooked && tiles.contains(&asset.id))
        .map(|asset| asset.id)
        .collect();
    assert_eq!(recooked, [tile_of(1, 0)]);
}

/// The cook of the test terrain with `edit` made to its files, refused, as one line.
fn refused(name: &str, data: &str, edit: impl FnOnce(&mut Vec<Generated>)) -> String {
    let (tree, _) = terrain_tree(name, data, edit);
    chain(&cook_on(&tree, Cook::Desktop, "out", 1).expect_err("refused"))
}

/// Edits the tile of cell (1, 0).
fn edit_tile(files: &mut [Generated], edit: impl FnOnce(&mut Vec<u8>)) {
    let file = files.iter_mut().find(|file| file.path.ends_with("hills.1.0.tile")).unwrap();
    edit(&mut file.bytes);
}

fn edit_samples(files: &mut [Generated], edit: impl FnOnce(&mut TileFile)) {
    edit_tile(files, |bytes| {
        let mut tile = TileFile::read(bytes).unwrap();
        edit(&mut tile);
        *bytes = tile.to_bytes();
    });
}

#[test]
fn each_refusal_names_its_field_or_its_tile() {
    let wrong_size = refused("terrain-size", "", |files| {
        edit_tile(files, |bytes| {
            *bytes = TileFile::filled(33, Control::default(), [255; 4], 0, [0, 0]).to_bytes()
        });
    });
    assert!(
        wrong_size.contains("hills.1.0.tile") && wrong_size.contains("33 samples a side"),
        "{wrong_size}"
    );
    let header = refused("terrain-header", "", |files| edit_tile(files, |bytes| bytes[0] = b'X'));
    assert!(header.contains("hills.1.0.tile") && header.contains("header"), "{header}");
    let layer = refused("terrain-layer", "", |files| {
        edit_samples(files, |tile| tile.control[3] = Control { base: 5, ..Control::default() }.pack());
    });
    assert!(layer.contains("sample (3, 0)") && layer.contains("base layer 5"), "{layer}");
    let seam = refused("terrain-seam", "", |files| edit_samples(files, |tile| tile.heights[17 * 5] ^= 1));
    assert!(
        seam.contains("`tiles`") && seam.contains("cell (0, 0)'s +X edge") && seam.contains("sample 5"),
        "{seam}"
    );
    let missing = refused("terrain-missing", "", |files| {
        let document = files.iter_mut().find(|file| file.path.ends_with(".terrain.ron")).unwrap();
        let mut terrain = terrain::read_document(&document.bytes).unwrap();
        terrain.cells.max = [1, 2];
        document.bytes = sapphire_serialize::to_ron(&terrain).unwrap().into_bytes();
    });
    assert!(missing.contains("`tiles`") && missing.contains("cell (0, 2) has no tile"), "{missing}");
    // Every channel is held at a seam, not only the heights: tile (1, 0)'s first column is (0, 0)'s last.
    type Crack = fn(&mut TileFile);
    let channels: [(&str, Crack); 3] = [
        ("control", |tile| tile.control[17 * 6] ^= 1 << 8),
        ("tint", |tile| tile.tint[17 * 6][0] ^= 1),
        ("cover", |tile| tile.cover[17 * 6][1] ^= 1),
    ];
    for (channel, edit) in channels {
        let seam = refused(&format!("terrain-seam-{channel}"), "", |files| edit_samples(files, edit));
        let expected = format!("cell (0, 0)'s +X edge's {channel} differs from cell (1, 0)'s at sample 6");
        assert!(seam.contains("`tiles`") && seam.contains(&expected), "{seam}");
    }
    // Cells at the ends of `i32` are refused by their reach, never overflowing to their far edge.
    for offset in [i32::MAX - 1, i32::MIN] {
        let far = refused(&format!("terrain-far-{offset}"), "", |files| {
            let document = files.iter_mut().find(|file| file.path.ends_with(".terrain.ron")).unwrap();
            let mut terrain = terrain::read_document(&document.bytes).unwrap();
            terrain.cells.min[0] = terrain.cells.min[0].wrapping_add(offset);
            terrain.cells.max[0] = terrain.cells.max[0].wrapping_add(offset);
            for entry in &mut terrain.tiles {
                entry.cell[0] = entry.cell[0].wrapping_add(offset);
            }
            document.bytes = sapphire_serialize::to_ron(&terrain).unwrap().into_bytes();
        });
        assert!(far.contains("`cells`") && far.contains("reach past"), "{far}");
    }
    let texture = refused("terrain-texture", "", |files| {
        let albedo = files.iter_mut().find(|file| file.path.ends_with("hills_sand_albedo.png")).unwrap();
        let image = ::image::RgbaImage::from_pixel(32, 32, ::image::Rgba([1, 2, 3, 255]));
        let mut bytes = Vec::new();
        ::image::DynamicImage::ImageRgba8(image)
            .write_to(&mut io::Cursor::new(&mut bytes), ::image::ImageFormat::Png)
            .unwrap();
        albedo.bytes = bytes;
    });
    assert!(texture.contains("`layers[2].albedo`") && texture.contains("`layers[0].albedo`"), "{texture}");
    // Terrain bakes a navmesh (M6 W12c), held to a seed as any zone's is.
    let navigation =
        refused("terrain-navigation", "navigation: Some((min: (0.0, 0.0), max: (32.0, 32.0))),", |_| {});
    assert!(navigation.contains("`navigation`") && navigation.contains("needs a spawner"), "{navigation}");
}

/// A kind of ground a terrain layer (M6 W13b): the cook resolves each `surfaces.layers` row to the layer's index
/// in the table it reads, sorted by layer, and the zone's footsteps read them; a name the table lacks is refused
/// by its row's field.
#[test]
fn a_zones_surfaces_name_a_kind_for_a_terrain_layer_by_its_name() {
    let surfaces = |rows: &str| {
        format!(
            r#"surfaces: Some((kinds: [(name: "stone"), (name: "grass"), (name: "gravel")], terrain: Some("grass"),
                layers: [{rows}])),"#
        )
    };
    let rows = r#"(layer: "scree", surface: "gravel"), (layer: "rock", surface: "stone")"#;
    let (tree, _) = terrain_tree("terrain-surfaces", &surfaces(rows), |_| {});
    let report = cook_on(&tree, Cook::Desktop, "out", 4).unwrap();
    let bytes = read_aligned(&by_id(&report, ZONE).output);
    let zone = Zone::read(&bytes).unwrap();
    let cooked = zone.presentation.surfaces.as_ref().expect("surfaces");
    let rows: Vec<(u8, u8)> = cooked.layers.iter().map(|row| (row.layer, row.surface)).collect();
    // The table's grass, rock, sand, soil, scree: rock is 1, scree 4; the kinds stone 0, gravel 2.
    assert_eq!(rows, [(1, 0), (4, 2)]);
    let map = sapphire_zone::SurfaceMap::new(cooked, std::iter::empty());
    assert!(map.names_layers());
    let kind = |layer: Option<u8>| map.ground_on(1_000_000, || layer).map(|ground| ground.name.to_string());
    assert_eq!(kind(Some(1)).as_deref(), Some("stone"));
    assert_eq!(kind(Some(4)).as_deref(), Some("gravel"));
    assert_eq!(kind(Some(2)).as_deref(), Some("grass"), "a layer no row names takes the terrain's kind");
    assert_eq!(kind(None).as_deref(), Some("grass"));

    let (tree, _) =
        terrain_tree("terrain-surfaces-bad", &surfaces(r#"(layer: "moss", surface: "stone")"#), |_| {});
    let refused = chain(&cook_on(&tree, Cook::Desktop, "out", 1).unwrap_err());
    assert!(refused.contains("surfaces.layers[0].layer") && refused.contains("`moss`"), "{refused}");
}

/// A zone on terrain lists an encounter as any zone does (M6 W13a, the nature zone's): the cook holds the
/// encounter to the zone's triggers and spawners with its field left out, which only the cook makes, and still
/// refuses one that doesn't fit. Its kinds of ground, a layer's among them, are left out with the field (M6 W13c,
/// the nature zone's): they name the terrain, which a zone without its field hasn't got.
#[test]
fn a_zone_on_terrain_holds_its_encounter_to_its_triggers_and_spawners() {
    const YARD: AssetId = AssetId::from_bytes([0x72; 16]);
    let zone = format!(
        r##"spawners: [(name: "gate", position: (1.0, 0.0, 1.0), yaw_degrees: 0.0, spawns: "warrior")],
            triggers: [(name: "yard", position: (0.0, 0.0, 0.0), volume: Sphere(radius: 2.0), event: "in_the_yard")],
            encounters: ["{YARD}"],
            surfaces: Some((kinds: [(name: "stone"), (name: "grass")], terrain: Some("grass"),
                layers: [(layer: "rock", surface: "stone")])),"##
    );
    let encounter = |tree: &Tree, event: &str| {
        let text = format!(
            r##"(type: "sapphire::zone::EncounterDocument", version: 1, data: (starts_on: "{event}", faction: 2,
                tokens: 1, waves: [(when: Start, spawners: ["gate"])]))"##
        );
        let path = tree.write("yard.encounter.ron", text.as_bytes());
        tree.sidecar(&path, YARD, ImportSettings::Encounter(encounter::EncounterSettings::default()));
    };
    let (tree, _) = terrain_tree("terrain-encounter", &zone, |_| {});
    encounter(&tree, "in_the_yard");
    let report = cook_on(&tree, Cook::Desktop, "out", 4).unwrap();
    assert!(by_id(&report, YARD).output.exists());

    let (tree, _) = terrain_tree("terrain-encounter-bad", &zone, |_| {});
    encounter(&tree, "at_the_well");
    let refused = chain(&cook_on(&tree, Cook::Desktop, "out", 4).unwrap_err());
    assert!(refused.contains("encounters[0]") && refused.contains("at_the_well"), "{refused}");
}
