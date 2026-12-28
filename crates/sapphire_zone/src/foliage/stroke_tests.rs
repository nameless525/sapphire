//! Strokes over placement (M6 G7): what a stroke takes and gives back, its determinism, and its tile.

use std::collections::{BTreeMap, BTreeSet};

use sapphire_serialize::cooked::AlignedVec;

use super::tests::{GROVE, cells_of, ground, grove};
use super::*;
use crate::grid::Grid;

/// A plant as comparable values: its kind, ID, root's bits and packed look.
type Plant = (u32, u64, [u32; 3], u32);

/// Tiles for `grid` holding `strokes`, each `(kind, stroke)` painted in order onto every cell it reaches.
fn tiles(grid: Grid, strokes: &[(&str, edit::Stroke)]) -> BTreeMap<CellCoord, Vec<u8>> {
    let mut tiles: BTreeMap<CellCoord, Vec<u8>> = BTreeMap::new();
    for (kind, stroke) in strokes {
        for cell in stroke.cells(grid) {
            let bytes = tiles.entry(cell).or_insert_with(|| edit::new_tile(grid, cell));
            let tile = StrokeTile::read(bytes).expect("a tile reads");
            tile.check_on(grid, cell).expect("its cell's");
            let writes = edit::paint(&tile, grid, kind, stroke).expect("paints");
            edit::apply(bytes, &writes);
        }
    }
    tiles
}

/// Every plant in the grove's cells of `grid`, with each cell's strokes from `tiles`.
fn plants(foliage: &FoliageDocument, grid: Grid, tiles: &BTreeMap<CellCoord, Vec<u8>>) -> BTreeSet<Plant> {
    let mut all = BTreeSet::new();
    for cell in cells_of(foliage, grid) {
        let tile = tiles.get(&cell).map(|bytes| StrokeTile::read(bytes).expect("reads"));
        let set = scatter_set(foliage, &ground, &Surroundings::default(), grid, cell, tile.as_ref())
            .expect("places");
        for run in &set.runs {
            for chunk in &set.chunks[run.first_chunk as usize..(run.first_chunk + run.chunk_count) as usize] {
                for at in chunk.first as usize..(chunk.first + chunk.count) as usize {
                    let (instance, id) = (set.instances[at], set.ids[at]);
                    all.insert((run.kind, id, instance.position.map(f32::to_bits), instance.packed));
                }
            }
        }
    }
    all
}

/// A clearing of ferns stroked out across four cells, and half of them stroked back into its middle.
fn clearing() -> [(&'static str, edit::Stroke); 2] {
    [
        ("fern", edit::Stroke { from: [-20.0, -6.0], to: [6.0, -6.0], radius: 7.0, density: 0 }),
        ("fern", edit::Stroke { from: [-8.0, -6.0], to: [-8.0, -6.0], radius: 6.0, density: 128 }),
    ]
}

/// Whether a root at `position` is in a square of `stroke`'s: one whose centre is within its capsule.
fn in_stroke(stroke: &edit::Stroke, position: [u32; 3]) -> bool {
    let [x, z] = edit::square_of(f32::from_bits(position[0]), f32::from_bits(position[2]));
    let centre = [(x as f32 + 0.5) * edit::SQUARE, (z as f32 + 0.5) * edit::SQUARE];
    let along = [stroke.to[0] - stroke.from[0], stroke.to[1] - stroke.from[1]];
    let length = along[0] * along[0] + along[1] * along[1];
    let to = [centre[0] - stroke.from[0], centre[1] - stroke.from[1]];
    let t = if length > 0.0 { ((to[0] * along[0] + to[1] * along[1]) / length).clamp(0.0, 1.0) } else { 0.0 };
    let off = [to[0] - along[0] * t, to[1] - along[1] * t];
    off[0] * off[0] + off[1] * off[1] <= stroke.radius * stroke.radius
}

/// The row's own proof at the placement's level: a kind stroked out of an area is gone from it, stroked back in
/// part is a share of what the rules place there, and nothing outside it moves, nor any survivor's ID.
#[test]
fn a_stroke_thins_and_fills_only_its_own_squares_and_moves_no_survivor() {
    let grove = grove();
    let grid = Grid { cell_size: 32.0 };
    let fern = grove.kind_index("fern").expect("ferns") as u32;
    let bare = plants(&grove, grid, &BTreeMap::new());
    let [(_, out), (_, back)] = clearing();
    let cleared = plants(&grove, grid, &tiles(grid, &clearing()[..1]));
    let refilled = plants(&grove, grid, &tiles(grid, &clearing()));
    let inside = |plant: &&Plant, stroke: &edit::Stroke| plant.0 == fern && in_stroke(stroke, plant.2);
    let ferns_there = bare.iter().filter(|plant| inside(plant, &out)).count();
    assert!(ferns_there > 40, "{ferns_there} ferns stand where the clearing goes");
    assert_eq!(cleared.iter().filter(|plant| inside(plant, &out)).count(), 0, "stroked out");
    assert_eq!(
        bare.iter().filter(|plant| !inside(plant, &out)).collect::<Vec<_>>(),
        cleared.iter().collect::<Vec<_>>(),
        "every other plant, oaks and grass in the clearing too, stands as it did, with its ID"
    );
    let rules_back = bare.iter().filter(|plant| inside(plant, &back)).count();
    let came_back = refilled.iter().filter(|plant| inside(plant, &back)).count();
    assert!(
        rules_back > 15 && came_back * 4 > rules_back && came_back * 4 < rules_back * 3,
        "{came_back} of the {rules_back} ferns the rules place came back at half"
    );
    assert!(
        refilled.is_subset(&bare) && cleared.is_subset(&refilled),
        "filling back adds only the rules' own"
    );

    // Thinning is nested: a lower byte keeps a subset of what a higher one keeps, and 255 keeps every one.
    let at = |density: u8| plants(&grove, grid, &tiles(grid, &[("fern", edit::Stroke { density, ..out })]));
    let (quarter, half, all) = (at(64), at(128), at(255));
    assert!(quarter.is_subset(&half) && half.is_subset(&bare) && quarter.len() < half.len());
    assert_eq!(all, bare, "255 is as the rules place");
}

/// The determinism the cook leans on, with strokes: each cell's set the same bytes at 1 and 8 threads, and the same
/// plants under three cuts of the grid, each cut's tiles painted with the same strokes.
#[test]
fn strokes_place_the_same_at_one_and_eight_threads_and_under_any_cut() {
    let grove = grove();
    let grid = Grid { cell_size: 32.0 };
    let painted = tiles(grid, &clearing());
    assert_eq!(painted.len(), 4, "the clearing reaches four cells: {:?}", painted.keys());
    let cells = cells_of(&grove, grid);
    let cook = |cell: CellCoord| {
        let tile = painted.get(&cell).map(|bytes| StrokeTile::read(bytes).expect("reads"));
        scatter_set(&grove, &ground, &Surroundings::default(), grid, cell, tile.as_ref())
            .expect("places")
            .to_cooked()
            .expect("writes")
    };
    let one: Vec<AlignedVec> = cells.iter().map(|&cell| cook(cell)).collect();
    let eight: Vec<AlignedVec> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..8)
            .map(|worker| {
                let (cells, cook) = (&cells, &cook);
                scope.spawn(move || {
                    let mine = cells.iter().enumerate().filter(|(index, _)| index % 8 == worker);
                    mine.map(|(index, &cell)| (index, cook(cell))).collect::<Vec<_>>()
                })
            })
            .collect();
        let mut made: Vec<(usize, AlignedVec)> =
            workers.into_iter().flat_map(|worker| worker.join().expect("a worker")).collect();
        made.sort_by_key(|(index, _)| *index);
        made.into_iter().map(|(_, bytes)| bytes).collect()
    });
    for (cell, (one, eight)) in cells.iter().zip(one.iter().zip(&eight)) {
        assert_eq!(one.as_slice(), eight.as_slice(), "cell {cell:?}");
    }
    let at_32 = plants(&grove, grid, &painted);
    for size in [64.0, 12.5] {
        let cut = Grid { cell_size: size };
        assert_eq!(at_32, plants(&grove, cut, &tiles(cut, &clearing())), "a {size} m cut");
    }
    assert_ne!(at_32, plants(&grove, grid, &BTreeMap::new()), "the strokes took something");
}

/// A tile's slots: a kind claims one, a stroke that changes nothing claims none, a kind painted back to as placed
/// frees its slot for another, and a ninth kind is refused while eight hold strokes.
#[test]
fn a_tile_claims_and_frees_its_kinds_slots() {
    let grid = Grid { cell_size: 32.0 };
    let cell = CellCoord { x: 0, z: 0 };
    let mut bytes = edit::new_tile(grid, cell);
    assert_eq!(bytes.len(), edit::HEADER + edit::SLOTS * 8 + edit::SLOTS * 16 * 16);
    let dab = |density| edit::Stroke { from: [5.0, 5.0], to: [5.0, 5.0], radius: 3.0, density };
    let paint = |bytes: &mut Vec<u8>, kind: &str, density| {
        let tile = StrokeTile::read(bytes).expect("reads");
        edit::paint(&tile, grid, kind, &dab(density)).map(|writes| edit::apply(bytes, &writes))
    };
    paint(&mut bytes, "oak", 255).expect("nothing to change");
    assert_eq!(bytes, edit::new_tile(grid, cell), "a stroke that changes nothing claims no slot");
    for kind in 0..edit::SLOTS {
        paint(&mut bytes, &format!("kind {kind}"), 0).expect("a slot each");
    }
    let refused = paint(&mut bytes, "ninth", 0).expect_err("every slot holds strokes");
    assert!(refused.contains("8 other kinds"), "{refused}");
    paint(&mut bytes, "kind 3", 255).expect("painted back");
    paint(&mut bytes, "ninth", 0).expect("takes the freed slot");
    let tile = StrokeTile::read(&bytes).expect("reads");
    assert_eq!(tile.slot_of(edit::kind_key("ninth")), Some(3));
    let zeroes = tile.plane_of(3).iter().filter(|&&byte| byte == 0).count();
    assert_eq!(zeroes, 9, "a dab of 3 m about (5, 5) is nine squares");

    let mut broken = bytes.clone();
    broken[edit::HEADER..edit::HEADER + 8].copy_from_slice(&edit::kind_key("kind 1").to_le_bytes());
    assert!(StrokeTile::read(&broken).is_err(), "two slots of one kind");
    assert!(StrokeTile::read(&bytes[..bytes.len() - 1]).is_err(), "short");
    let tile = StrokeTile::read(&bytes).expect("reads");
    assert!(tile.check_on(Grid { cell_size: 64.0 }, cell).is_err(), "another grid's");
    assert!(tile.check_on(grid, CellCoord { x: 1, z: 0 }).is_err(), "another cell's");
}

/// Version 2's strokes: a version 1 document reads with none, and a cell or a tile named twice is refused by field.
#[test]
fn a_documents_strokes_are_a_tile_a_cell() {
    let first =
        FoliageDocument::from_ron(&GROVE.replace("version: 5,", "version: 1,")).expect("version 1 reads");
    assert_eq!(first, grove(), "with no strokes");
    let tile = |n: u8| format!("\"00000000-0000-4000-8000-0000000000{n:02x}\"");
    let with = |strokes: &str| {
        GROVE.replace("        kinds: [", &format!("        strokes: [{strokes}],\n        kinds: ["))
    };
    let two = format!("(cell: (0, 0), tile: {}), (cell: (1, 0), tile: {})", tile(1), tile(2));
    let good = FoliageDocument::from_ron(&with(&two)).expect("reads");
    let second = AssetId::from_text("00000000-0000-4000-8000-000000000002");
    assert_eq!(good.stroke_tile(CellCoord { x: 1, z: 0 }), Some(second));
    for (strokes, field) in [
        (format!("(cell: (0, 0), tile: {}), (cell: (0, 0), tile: {})", tile(1), tile(2)), "strokes[1].cell"),
        (format!("(cell: (0, 0), tile: {}), (cell: (1, 0), tile: {})", tile(1), tile(1)), "strokes[1].tile"),
        // Past the zone's reach, the last with no positive of its own.
        (format!("(cell: (0, 2000000000), tile: {})", tile(1)), "strokes[0].cell"),
        (format!("(cell: ({}, 0), tile: {})", i32::MIN, tile(1)), "strokes[0].cell"),
    ] {
        let error = FoliageDocument::from_ron(&with(&strokes)).expect_err("refused").to_string();
        assert!(error.contains(field), "{error}");
    }
}

/// A tile records its grid's cell size, as its side in squares is the same for several: a 32 m cell's tile is
/// refused on a 29 m grid, whose cells are 16 squares a side too (a fix after its review).
#[test]
fn a_tile_of_another_cell_size_is_refused() {
    let cell = CellCoord { x: 1, z: 0 };
    let bytes = edit::new_tile(Grid { cell_size: 32.0 }, cell);
    let tile = StrokeTile::read(&bytes).expect("reads");
    assert_eq!(tile.side(), 16);
    tile.check_on(Grid { cell_size: 32.0 }, cell).expect("its own grid");
    let why = tile.check_on(Grid { cell_size: 29.0 }, cell).expect_err("another cell size");
    assert!(why.contains("32 m cells") && why.contains("29 m"), "{why}");
}

/// A slot whose kind the document no longer has is claimed again, its strokes cleared, where with every slot taken
/// a stroke was refused (a fix after its review).
#[test]
fn a_slot_of_a_kind_gone_is_claimed_again() {
    let grid = Grid { cell_size: 16.0 };
    let cell = CellCoord { x: 0, z: 0 };
    let dab = edit::Stroke { from: [4.0, 4.0], to: [4.0, 4.0], radius: 2.0, density: 0 };
    let mut bytes = edit::new_tile(grid, cell);
    for n in 0..edit::SLOTS {
        let writes = edit::paint(&StrokeTile::read(&bytes).expect("reads"), grid, &format!("old {n}"), &dab);
        edit::apply(&mut bytes, &writes.expect("a free slot"));
    }
    let full = StrokeTile::read(&bytes).expect("reads");
    for radius in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        let invalid = edit::Stroke { radius, ..dab };
        assert_eq!(edit::paint(&full, grid, "fern", &invalid).unwrap_err(), invalid.check().unwrap_err());
        assert!(edit::paint_for(&full, grid, "fern", &invalid, &[]).is_err());
    }
    let why = edit::paint(&full, grid, "fern", &dab).expect_err("every slot taken");
    assert!(why.contains("8 other kinds"), "{why}");
    let kinds = [edit::kind_key("fern"), edit::kind_key("old 1")];
    let writes =
        edit::paint_for(&full, grid, "fern", &dab, &kinds).expect("old 0's slot, gone from the document");
    edit::apply(&mut bytes, &writes);
    let tile = StrokeTile::read(&bytes).expect("reads");
    let slot = tile.slot_of(edit::kind_key("fern")).expect("claimed");
    assert_eq!(slot, 0, "the first slot of a kind gone");
    assert_eq!(tile.slot_of(edit::kind_key("old 0")), None, "its kind's strokes gone");
    let painted = tile.plane_of(slot).iter().filter(|&&byte| byte == 0).count();
    let kept = tile.plane_of(slot).iter().filter(|&&byte| byte == edit::AS_PLACED).count();
    assert_eq!(painted + kept, tile.plane_of(slot).len(), "cleared, then the dab");
    assert!(painted > 0);
}

/// A stroke's length is capped, so the cells it may reach are bounded before any tile is written (a fix after its
/// review).
#[test]
fn a_stroke_too_long_is_refused() {
    let long = edit::Stroke { from: [0.0, 0.0], to: [2000.0, 0.0], radius: 4.0, density: 0 };
    let why = long.check().expect_err("too long");
    assert!(why.contains("at most 1024 m"), "{why}");
    edit::Stroke { to: [1000.0, 0.0], ..long }.check().expect("long enough");
}
