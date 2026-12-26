use super::*;
use crate::terrain::tile::{HEADER_LEN, check_write, file_len};
use crate::terrain::{TileError, check_seams};

/// A millimetre a step: 0 is 0 m and 65,535 is 65.535 m.
const RANGE: HeightRange = HeightRange { min: 0.0, max: 65.535 };
/// 4 m cells: tiles of 5 samples a side.
const GRID: Grid = Grid { cell_size: 4.0 };
const SIDE: u32 = 5;

fn flat(height: u16) -> TileFile {
    TileFile::filled(SIDE, Control::default(), [255; 4], height, [0, 0])
}

fn one(tile: TileFile) -> BTreeMap<CellCoord, TileFile> {
    BTreeMap::from([(CellCoord { x: 0, z: 0 }, tile)])
}

/// The four cells about the origin's +X +Z corner, (0, 0) to (1, 1).
fn four(height: u16) -> BTreeMap<CellCoord, TileFile> {
    [(0, 0), (1, 0), (0, 1), (1, 1)].into_iter().map(|(x, z)| (CellCoord { x, z }, flat(height))).collect()
}

fn brush(centre: [f32; 2], radius: f32) -> Brush {
    Brush { centre, radius, strength: 1.0, falloff: 0.0 }
}

/// `tiles` with `edit` stroked onto them through their bytes, as a binary document would, every write checked by
/// the tile's own rule and past the header.
fn stroked(
    tiles: &BTreeMap<CellCoord, TileFile>,
    edit: Edit,
    brush: &Brush,
) -> BTreeMap<CellCoord, TileFile> {
    let writes = stroke(tiles, RANGE, edit, brush).expect("strokes");
    let mut out = tiles.clone();
    for (cell, writes) in writes {
        let mut bytes = tiles[&cell].to_bytes();
        for write in &writes {
            assert!(write.at >= HEADER_LEN, "never the header: {}", write.at);
            check_write(&bytes, write.at, &write.bytes).expect("a write the tile takes");
        }
        apply(&mut bytes, &writes);
        out.insert(cell, TileFile::read(&bytes).expect("still a tile"));
    }
    out
}

fn heights(tile: &TileFile) -> Vec<Vec<u16>> {
    (0..SIDE).map(|j| (0..SIDE).map(|i| tile.height(i, j)).collect()).collect()
}

fn origin() -> CellCoord {
    CellCoord { x: 0, z: 0 }
}

#[test]
fn a_raise_moves_each_sample_its_weight_and_clamps_to_the_range() {
    // A hard 1.5 m disc about (2, 2): the sample and its eight neighbours, the farthest 1.414 m away.
    let raised = stroked(&one(flat(1000)), Edit::Raise(1.0), &brush([2.0, 2.0], 1.5));
    let expected: Vec<Vec<u16>> = vec![
        vec![1000; 5],
        vec![1000, 2000, 2000, 2000, 1000],
        vec![1000, 2000, 2000, 2000, 1000],
        vec![1000, 2000, 2000, 2000, 1000],
        vec![1000; 5],
    ];
    assert_eq!(heights(&raised[&origin()]), expected);
    // A whole falloff of 2 m: full at the centre, half at 1 m (t = 0.5, 3t² − 2t³ = 0.5), and at √2 m t = 0.2929,
    // 0.2071 of the way.
    let soft = Brush { falloff: 1.0, ..brush([2.0, 2.0], 2.0) };
    let eased = stroked(&one(flat(1000)), Edit::Raise(1.0), &soft);
    let tile = &eased[&origin()];
    assert_eq!(
        (tile.height(2, 2), tile.height(1, 2), tile.height(3, 3), tile.height(0, 2)),
        (2000, 1500, 1207, 1000)
    );
    // Half strength halves it.
    let half =
        stroked(&one(flat(1000)), Edit::Raise(1.0), &Brush { strength: 0.5, ..brush([2.0, 2.0], 0.5) });
    assert_eq!(half[&origin()].height(2, 2), 1500);
    // Clamped at both ends of the range.
    let top = stroked(&one(flat(65_000)), Edit::Raise(10.0), &brush([2.0, 2.0], 0.5));
    assert_eq!(top[&origin()].height(2, 2), u16::MAX);
    let bottom = stroked(&one(flat(300)), Edit::Lower(10.0), &brush([2.0, 2.0], 0.5));
    assert_eq!(bottom[&origin()].height(2, 2), 0);
}

#[test]
fn a_stroke_writes_a_run_a_row_of_only_what_it_changed() {
    let writes = stroke(&one(flat(1000)), RANGE, Edit::Raise(1.0), &brush([2.0, 2.0], 1.5)).expect("strokes");
    assert_eq!(writes.len(), 1);
    let [_, _, heights_at, _] = channel_offsets(SIDE);
    let runs: Vec<(usize, usize)> = writes[0].1.iter().map(|write| (write.at, write.bytes.len())).collect();
    // Rows 1 to 3, samples 1 to 3: three heights of two bytes a row.
    let expected: Vec<(usize, usize)> = (1..4).map(|j| (heights_at + (j * 5 + 1) * 2, 6)).collect();
    assert_eq!(runs, expected);
    assert_eq!(
        writes[0].1[0].bytes,
        [2000_u16, 2000, 2000].iter().flat_map(|h| h.to_le_bytes()).collect::<Vec<_>>()
    );
    // Nothing to change is no write, and a brush off every tile touches none.
    let flattened =
        stroke(&one(flat(1000)), RANGE, Edit::Flatten(1.0), &brush([2.0, 2.0], 3.0)).expect("strokes");
    assert!(flattened.is_empty());
    let away = stroke(&one(flat(1000)), RANGE, Edit::Raise(1.0), &brush([40.0, 40.0], 3.0)).expect("strokes");
    assert!(away.is_empty());
}

#[test]
fn an_edit_across_a_corner_writes_every_tile_holding_a_sample_and_the_seams_hold() {
    let tiles = four(1000);
    let edits = [
        Edit::Raise(2.0),
        Edit::Smooth,
        Edit::Paint(3),
        Edit::Tint([200, 100, 50]),
        Edit::Cover { density: 180, layer: 2 },
        Edit::Hole(true),
        Edit::Navigation(false),
    ];
    let soft = Brush { falloff: 0.5, ..brush([4.0, 4.0], 2.5) };
    let mut now = tiles;
    for edit in edits {
        let before = now.clone();
        now = stroked(&now, edit, &soft);
        assert_ne!(now, before, "{edit:?} changed something");
        check_seams(now.iter().map(|(cell, tile)| (*cell, tile)))
            .unwrap_or_else(|error| panic!("{edit:?}: {error}"));
        for tile in now.values() {
            tile.check(SIDE, GRID.cell_size, MAX_LAYERS).unwrap_or_else(|error| panic!("{edit:?}: {error}"));
        }
    }
    // The corner, world (4, 4), is each tile's own corner: raised alike in all four.
    let corner = [((0, 0), (4, 4)), ((1, 0), (0, 4)), ((0, 1), (4, 0)), ((1, 1), (0, 0))];
    let at = |(x, z): (i32, i32), (i, j): (u32, u32)| now[&CellCoord { x, z }].height(i, j);
    let first = at(corner[0].0, corner[0].1);
    assert!(first > 2500, "raised by about 2 m at full weight: {first}");
    assert!(corner.iter().all(|&(cell, sample)| at(cell, sample) == first));
    // A hole about the corner is in each of the four squares that meet there, each in its own tile.
    let squares = [((0, 0), (3, 3)), ((1, 0), (0, 3)), ((0, 1), (3, 0)), ((1, 1), (0, 0))];
    for ((x, z), (i, j)) in squares {
        let control = now[&CellCoord { x, z }].control(i, j);
        assert!(control.hole && control.no_navigation, "cell ({x}, {z}) square ({i}, {j})");
    }
}

#[test]
fn smooth_takes_a_sample_toward_the_mean_about_it() {
    let mut spike = flat(1000);
    let at = spike.index_of(2, 2);
    spike.heights[at] = 1900;
    let smoothed = stroked(&one(spike), Edit::Smooth, &brush([2.0, 2.0], 0.5));
    // (8 × 1000 + 1900) / 9 = 1100.
    assert_eq!(smoothed[&origin()].height(2, 2), 1100);
    // At the terrain's edge it means what the tiles hold: a corner and its three neighbours.
    let mut corner = flat(1000);
    corner.heights[0] = 1400;
    let smoothed = stroked(&one(corner), Edit::Smooth, &brush([0.0, 0.0], 0.5));
    assert_eq!(smoothed[&origin()].height(0, 0), 1100);
}

#[test]
fn flatten_goes_toward_its_height_and_refuses_one_outside_the_range() {
    let soft = Brush { strength: 0.25, ..brush([2.0, 2.0], 0.5) };
    let flattened = stroked(&one(flat(1000)), Edit::Flatten(3.0), &soft);
    assert_eq!(flattened[&origin()].height(2, 2), 1500);
    let error = stroke(&one(flat(1000)), RANGE, Edit::Flatten(70.0), &soft).expect_err("outside");
    assert!(error.to_string().contains("`edit`") && error.to_string().contains("outside"), "{error}");
}

#[test]
fn paint_raises_a_layers_share_in_the_base_or_overlay_it_holds_or_takes_the_weaker() {
    let control = |base, overlay, blend| Control { base, overlay, blend, ..Control::default() };
    // Neither layer: it takes the overlay, at its weight.
    assert_eq!(paint(control(0, 0, 0), 2, 0.5), control(0, 2, 128));
    // The overlay's already: its blend rises by half of what it lacks.
    assert_eq!(paint(control(0, 2, 101), 2, 0.5), control(0, 2, 178));
    // The base's: the blend falls.
    assert_eq!(paint(control(2, 1, 200), 2, 0.5), control(2, 1, 100));
    // Neither, with the overlay the stronger: it takes the base.
    assert_eq!(paint(control(0, 1, 200), 3, 0.5), control(3, 1, 128));
    // Replacing either weaker layer requires a representable share.
    for blend in [127, 128] {
        let old = control(0, 1, blend);
        assert_eq!(paint(old, 3, 0.001), old);
    }
    assert_eq!(paint(control(0, 1, 127), 3, 0.01), control(0, 3, 3));
    assert_eq!(paint(control(0, 1, 128), 3, 0.01), control(3, 1, 252));
    // Whole: the layer alone.
    assert_eq!(paint(control(0, 1, 200), 3, 1.0), control(3, 3, 0));
    let hole = Control { hole: true, ..control(0, 0, 0) };
    assert!(paint(hole, 1, 1.0).hole, "a square's bits stay");

    let painted = stroked(&one(flat(1000)), Edit::Paint(5), &brush([2.0, 2.0], 0.5));
    assert_eq!(painted[&origin()].control(2, 2), control(5, 5, 0));
    let refused = stroke(&one(flat(1000)), RANGE, Edit::Paint(8), &brush([2.0, 2.0], 0.5)).expect_err("past");
    assert!(refused.to_string().contains("`edit`"), "{refused}");
}

#[test]
fn a_hole_takes_the_squares_whose_centres_weigh_half_and_never_a_last_row() {
    // A 1 m disc about (1.5, 1.5) holds square (1, 1)'s centre alone.
    let cut = stroked(&one(flat(1000)), Edit::Hole(true), &brush([1.5, 1.5], 1.0));
    let holes: Vec<(u32, u32)> = (0..SIDE)
        .flat_map(|j| (0..SIDE).map(move |i| (i, j)))
        .filter(|&(i, j)| cut[&origin()].control(i, j).hole)
        .collect();
    assert_eq!(holes, [(1, 1)]);
    // Over the tile's +X +Z corner, no square of its own: only (3, 3) is its.
    let corner = stroked(&one(flat(1000)), Edit::Hole(true), &brush([4.0, 4.0], 1.0));
    let tile = &corner[&origin()];
    assert!(tile.control(3, 3).hole);
    assert!((0..SIDE).all(|k| !tile.control(4, k).hole && !tile.control(k, 4).hole));
    tile.check(SIDE, GRID.cell_size, MAX_LAYERS).expect("a cook takes it");
    // Filled again, and the navmesh's bit likewise.
    let filled = stroked(&corner, Edit::Hole(false), &brush([4.0, 4.0], 1.0));
    assert_eq!(filled[&origin()], flat(1000));
    let kept_out = stroked(&one(flat(1000)), Edit::Navigation(false), &brush([1.5, 1.5], 1.0));
    assert!(kept_out[&origin()].control(1, 1).no_navigation);
    let let_in = stroked(&kept_out, Edit::Navigation(true), &brush([1.5, 1.5], 1.0));
    assert_eq!(let_in[&origin()], flat(1000));
}

#[test]
fn tint_and_cover_move_toward_their_values() {
    let half = Brush { strength: 0.5, ..brush([2.0, 2.0], 0.5) };
    let tinted = stroked(&one(flat(1000)), Edit::Tint([55, 155, 255]), &half);
    assert_eq!(tinted[&origin()].tint[tinted[&origin()].index_of(2, 2)], [155, 205, 255, 255]);
    let covered = stroked(&one(flat(1000)), Edit::Cover { density: 200, layer: 3 }, &half);
    assert_eq!(covered[&origin()].cover[covered[&origin()].index_of(2, 2)], [100, 3]);
    // Under half the weight bare ground takes the layer, and another layer's grass only thins: no ring of it
    // grows about a painted patch.
    let light = Brush { strength: 0.25, ..half };
    let covered = stroked(&one(flat(1000)), Edit::Cover { density: 200, layer: 3 }, &light);
    assert_eq!(covered[&origin()].cover[covered[&origin()].index_of(2, 2)], [50, 3]);
    let mut grass = flat(1000);
    grass.cover.fill([100, 0]);
    let thinned = stroked(&one(grass.clone()), Edit::Cover { density: 200, layer: 3 }, &light);
    assert_eq!(thinned[&origin()].cover[thinned[&origin()].index_of(2, 2)], [75, 0]);
    let thickened = stroked(&one(grass), Edit::Cover { density: 200, layer: 0 }, &light);
    assert_eq!(thickened[&origin()].cover[thickened[&origin()].index_of(2, 2)], [125, 0]);
}

#[test]
fn light_cover_strokes_again_and_again_replace_another_layers_grass() {
    // A meadow of layer 0 at 100, stroked with layer 3 at 0.3 until it holds: thinned to bare, then layer 3's.
    let mut meadow = flat(1000);
    meadow.cover.fill([100, 0]);
    let mut tiles = one(meadow);
    let light = Brush { strength: 0.3, ..brush([2.0, 2.0], 0.5) };
    let mut seen = Vec::new();
    for _ in 0..40 {
        tiles = stroked(&tiles, Edit::Cover { density: 200, layer: 3 }, &light);
        let tile = &tiles[&origin()];
        seen.push(tile.cover[tile.index_of(2, 2)]);
    }
    assert!(seen.contains(&[0, 0]), "thinned to bare: {seen:?}");
    let last = *seen.last().expect("strokes");
    assert_eq!(last[1], 3, "the brush's layer at the end: {seen:?}");
    assert!(last[0] >= 190, "near the brush's density: {seen:?}");
}

#[test]
fn a_new_tile_meets_its_neighbours_edges_and_corners_and_keeps_its_own_squares() {
    // Three of the four cells about the corner, sculpted and painted, a hole in each square by the corner; the
    // fourth, (1, 1), new and flat.
    let mut tiles = four(1000);
    tiles.remove(&CellCoord { x: 1, z: 1 });
    for edit in
        [Edit::Raise(2.0), Edit::Paint(3), Edit::Tint([10, 20, 30]), Edit::Cover { density: 90, layer: 1 }]
    {
        tiles = stroked(&tiles, edit, &Brush { falloff: 0.7, ..brush([4.0, 4.5], 3.0) });
    }
    tiles = stroked(&tiles, Edit::Hole(true), &brush([4.0, 4.0], 1.0));
    let cell = CellCoord { x: 1, z: 1 };
    let mut new = TileFile::read(&new_tile(GRID, RANGE, 7.0, 2).expect("a tile")).expect("reads");
    meet_neighbours(&mut new, cell, &tiles).expect("meets them");
    assert_ne!(new.height(0, 0), 7000, "the corner is its neighbours'");
    assert_eq!(new.height(2, 2), 7000, "its inside is its own");
    assert!(!new.control(0, 0).hole, "the hole is its neighbours' squares, not its own");
    tiles.insert(cell, new.clone());
    check_seams(tiles.iter().map(|(cell, tile)| (*cell, tile))).expect("the seams hold");
    new.check(SIDE, GRID.cell_size, MAX_LAYERS).expect("a cook takes it");
    // A new tile at −X and at −Z of one with holes and no-navigation along its first column and row: their squares'
    // bits stay the neighbour's, and the new tile's last column and row, the same samples, take none of them.
    let mut marked = flat(1000);
    for k in 0..SIDE - 1 {
        for (i, j) in [(0, k), (k, 0)] {
            let at = marked.index_of(i, j);
            marked.control[at] |= Control::HOLE | Control::NO_NAVIGATION;
        }
    }
    marked.check(SIDE, GRID.cell_size, MAX_LAYERS).expect("a tile");
    let marked = one(marked);
    for cell in [CellCoord { x: -1, z: 0 }, CellCoord { x: 0, z: -1 }] {
        let mut new = TileFile::read(&new_tile(GRID, RANGE, 3.0, 1).expect("a tile")).expect("reads");
        meet_neighbours(&mut new, cell, &marked).expect("meets it");
        for k in 0..SIDE {
            for (i, j) in [(SIDE - 1, k), (k, SIDE - 1)] {
                let control = new.control(i, j);
                assert!(
                    !control.hole && !control.no_navigation,
                    "cell ({}, {})'s ({i}, {j})",
                    cell.x,
                    cell.z
                );
            }
        }
        assert_eq!(new.height(SIDE - 1, 0).min(new.height(0, SIDE - 1)), 1000, "the shared samples' heights");
        new.check(SIDE, GRID.cell_size, MAX_LAYERS).expect("a cook takes it");
        let mut both = marked.clone();
        both.insert(cell, new);
        check_seams(both.iter().map(|(cell, tile)| (*cell, tile))).expect("the seams hold");
    }
    // A neighbour of another side is refused, the tile unchanged.
    let mut odd = four(1000);
    odd.insert(CellCoord { x: 0, z: 0 }, TileFile::filled(9, Control::default(), [255; 4], 0, [0, 0]));
    let before = new.clone();
    let mut again = new.clone();
    let refused =
        meet_neighbours(&mut again, CellCoord { x: 1, z: 0 }, &odd).expect_err("refused").to_string();
    assert!(refused.contains("`tiles`"), "{refused}");
    assert_eq!(again, before);
}

#[test]
fn a_brush_or_tiles_that_cant_be_are_refused_by_field() {
    let tiles = one(flat(1000));
    let refused =
        |edit: Edit, brush: Brush| stroke(&tiles, RANGE, edit, &brush).expect_err("refused").to_string();
    let good = brush([2.0, 2.0], 1.0);
    assert!(refused(Edit::Smooth, Brush { radius: 0.0, ..good }).contains("`brush.radius`"));
    assert!(refused(Edit::Smooth, Brush { radius: 300.0, ..good }).contains("`brush.radius`"));
    assert!(refused(Edit::Smooth, Brush { strength: 1.5, ..good }).contains("`brush.strength`"));
    assert!(refused(Edit::Smooth, Brush { falloff: f32::NAN, ..good }).contains("`brush.falloff`"));
    assert!(refused(Edit::Smooth, Brush { centre: [f32::INFINITY, 0.0], ..good }).contains("`brush.centre`"));
    assert!(refused(Edit::Raise(-1.0), good).contains("`edit`"));
    let mut mixed = four(1000);
    mixed.insert(CellCoord { x: 2, z: 0 }, TileFile::filled(9, Control::default(), [255; 4], 0, [0, 0]));
    let error = stroke(&mixed, RANGE, Edit::Smooth, &good).expect_err("refused").to_string();
    assert!(error.contains("`tiles`"), "{error}");
}

#[test]
fn a_brush_names_the_cells_whose_tiles_it_reaches() {
    let cells = |centre, radius| brush(centre, radius).cells(SIDE);
    let at = |list: &[(i32, i32)]| list.iter().map(|&(x, z)| CellCoord { x, z }).collect::<Vec<_>>();
    // Inside cell (0, 0).
    assert_eq!(cells([2.0, 2.0], 0.5), at(&[(0, 0)]));
    // Over the corner: all four that meet there.
    assert_eq!(cells([4.0, 4.0], 0.5), at(&[(0, 0), (0, 1), (1, 0), (1, 1)]));
    // Below the origin.
    assert_eq!(cells([-2.0, -2.0], 0.5), at(&[(-1, -1)]));
}

#[test]
fn a_stroke_writes_the_same_bytes_on_every_machine() {
    // A digest of a stroke that eases, smooths and paints over a corner, held so a machine that works it out
    // otherwise fails here (CI runs it on x86-64 and on Arm).
    let mut tiles = four(1000);
    for (cell, tile) in &mut tiles {
        for (index, height) in tile.heights.iter_mut().enumerate() {
            *height = (1000 + index as i32 * 37 + cell.x * 11 - cell.z * 7) as u16;
        }
    }
    let soft = Brush { centre: [3.3, 4.7], radius: 3.1, strength: 0.7, falloff: 0.6 };
    let mut digest: u64 = 0xcbf2_9ce4_8422_2325;
    for edit in [Edit::Raise(1.3), Edit::Smooth, Edit::Paint(2), Edit::Tint([10, 20, 30])] {
        for (cell, writes) in stroke(&tiles, RANGE, edit, &soft).expect("strokes") {
            for write in writes {
                let bytes = [cell.x.to_le_bytes(), cell.z.to_le_bytes(), (write.at as i32).to_le_bytes()];
                for byte in bytes.iter().flatten().chain(&write.bytes) {
                    digest = (digest ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
                }
            }
        }
        tiles = stroked(&tiles, edit, &soft);
    }
    assert_eq!(digest, 0x6b92_0e29_0e93_0799, "the strokes' writes, digested (Apple M5 Max, 2026-12-08)");
}

#[test]
fn a_new_tile_is_flat_on_one_layer_and_refuses_what_cant_be() {
    let bytes = new_tile(GRID, RANGE, 2.5, 3).expect("a tile");
    assert_eq!(bytes.len(), file_len(SIDE));
    let tile = TileFile::read(&bytes).expect("reads");
    tile.check(SIDE, GRID.cell_size, MAX_LAYERS).expect("a cook takes it");
    let layer = Control { base: 3, overlay: 3, ..Control::default() };
    assert_eq!(tile, TileFile::filled(SIDE, layer, [255; 4], 2500, [0, 0]));
    let refused =
        |grid, height, layer| new_tile(grid, RANGE, height, layer).expect_err("refused").to_string();
    assert!(refused(Grid { cell_size: 3.0 }, 0.0, 0).contains("`grid.cell_size`"));
    assert!(refused(GRID, 66.0, 0).contains("`height`"));
    assert!(refused(GRID, 0.0, 8).contains("`layer`"));
    for cell_size in [2.0, 1026.0, f32::MAX] {
        assert!(refused(Grid { cell_size }, 0.0, 0).contains("grid.cell_size"));
    }
    for max in [0.0, -1.0, 20000.0, f32::INFINITY] {
        let invalid = HeightRange { min: 0.0, max };
        assert!(new_tile(GRID, invalid, 0.0, 0).is_err());
        assert!(Edit::Raise(0.0).check(invalid).is_err());
    }
}

#[test]
fn a_write_a_tile_cant_hold_is_refused_by_its_sample() {
    let bytes = flat(1000).to_bytes();
    let [control, tint, heights_at, _] = channel_offsets(SIDE);
    let sample = |error: TileError| match error {
        TileError::Sample { i, j, .. } => (i, j),
        other => panic!("not by its sample: {other}"),
    };
    // A spare bit, whole and as one byte of a word.
    let spare = check_write(&bytes, control + 4, &(1_u32 << 20).to_le_bytes()).expect_err("spare");
    assert_eq!(sample(spare), (1, 0));
    assert!(check_write(&bytes, control + 4 * 7 + 2, &[0x10]).is_err(), "bit 20, by its own byte");
    // A hole on the last column, and on the last row.
    let hole = Control::HOLE.to_le_bytes();
    assert_eq!(sample(check_write(&bytes, control + 4 * 4, &hole).expect_err("last column")), (4, 0));
    assert_eq!(sample(check_write(&bytes, control + 4 * 21, &hole).expect_err("last row")), (1, 4));
    check_write(&bytes, control + 4 * 6, &hole).expect("a square's own");
    // A tint's spare byte.
    let error = check_write(&bytes, tint + 4 * 3, &[9, 9, 9, 0]).expect_err("spare byte");
    assert_eq!(sample(error), (3, 0));
    check_write(&bytes, tint + 4 * 3, &[9, 9, 9]).expect("the colour alone");
    // Heights take any bytes.
    check_write(&bytes, heights_at, &[0xff; 50]).expect("heights");
}

/// What a running game takes of a pushed stroke (M6 W14b): the writes laid on a tile's channels in order give the
/// tile the stroke's writes give its file, two strokes' writes one after the other give both, and a write outside the
/// body or one the format can't hold leaves the tile as it was.
#[test]
fn writes_laid_on_a_tile_give_what_they_give_its_file() {
    let tiles = four(1000);
    let raise = stroke(&tiles, RANGE, Edit::Raise(0.5), &brush([4.0, 4.0], 3.0)).expect("strokes");
    let raised = stroked(&tiles, Edit::Raise(0.5), &brush([4.0, 4.0], 3.0));
    let hole = stroke(&raised, RANGE, Edit::Hole(true), &brush([4.0, 4.0], 2.0)).expect("strokes");
    let holed = stroked(&raised, Edit::Hole(true), &brush([4.0, 4.0], 2.0));
    assert_eq!(raise.len(), 4, "every tile at the corner");
    for (cell, writes) in &raise {
        let mut tile = tiles[cell].clone();
        apply_writes(&mut tile, writes).expect("the stroke's own writes");
        assert_eq!(tile, raised[cell], "{cell:?}");
        let more = hole.iter().find(|(other, _)| other == cell).map_or(&[][..], |(_, writes)| writes);
        apply_writes(&mut tile, more).expect("the next stroke's");
        assert_eq!(tile, holed[cell], "{cell:?}, both strokes");
    }

    let mut tile = flat(1000);
    let file = file_len(SIDE);
    for (at, len) in [(HEADER_LEN - 2, 4), (file - 1, 2), (usize::MAX, 2)] {
        let error = apply_writes(&mut tile, &[Write { at, bytes: vec![0; len] }]).expect_err("outside");
        assert_eq!(error, TileError::Outside { at, len, file });
    }
    let [control, ..] = channel_offsets(SIDE);
    let good = Write { at: HEADER_LEN + 4 * SIDE as usize * SIDE as usize * 2, bytes: vec![7, 7] };
    let spare = Write { at: control, bytes: (1_u32 << 20).to_le_bytes().to_vec() };
    assert!(matches!(apply_writes(&mut tile, &[good, spare]), Err(TileError::Sample { i: 0, j: 0, .. })));
    assert_eq!(tile, flat(1000), "none of a refused list lands");

    let [_, tint, heights, cover] = channel_offsets(SIDE);
    let writes = [
        Write { at: tint - 1, bytes: vec![0, 20, 30] },
        Write { at: tint + 1, bytes: vec![40, 50] },
        Write { at: heights - 1, bytes: vec![255, 11, 12] },
        Write { at: heights + 1, bytes: vec![13] },
        Write { at: cover - 1, bytes: vec![14, 15, 16] },
    ];
    let mut expected = tile.to_bytes();
    for write in &writes {
        expected[write.at..write.at + write.bytes.len()].copy_from_slice(&write.bytes);
    }
    let original_storage = tile.heights.as_ptr();
    apply_writes(&mut tile, &writes).unwrap();
    assert_eq!(tile.heights.as_ptr(), original_storage);
    assert_eq!(tile.to_bytes(), expected);
}

/// A foliage stroke's cover (M6 G8): a capsule, hard-edged, each sample asked by its cover and its place, a seam's
/// in every tile that holds it, nothing else of a tile touched.
#[test]
fn a_foliage_strokes_cover_is_its_capsule_on_both_sides_of_a_seam() {
    let tiles = four(1000);
    // Along z = 2 from x = 2 to x = 6, 1 m to each side: x 1 to 7, across the seam at x = 4.
    let stroke = Stroke { from: [2.0, 2.0], to: [6.0, 2.0], radius: 1.0, density: 200 };
    assert_eq!(cells_under(&stroke, SIDE), [CellCoord { x: 0, z: 0 }, CellCoord { x: 1, z: 0 }]);
    let writes = stroke_cover(&tiles, &stroke, |[x, _], [density, _]| {
        assert_eq!(density, 0, "each sample once, from the tiles as they were");
        [stroke.density, u8::from(x >= 4.0)]
    })
    .expect("strokes");
    let mut after = tiles.clone();
    for (cell, writes) in &writes {
        apply_writes(after.get_mut(cell).expect("one of the four"), writes).expect("writes a tile takes");
    }
    check_seams(after.iter().map(|(cell, tile)| (*cell, tile))).expect("the seam holds");
    let covers = |cell: CellCoord, j: u32| -> Vec<[u8; 2]> {
        let tile = &after[&cell];
        (0..SIDE).map(|i| tile.cover[tile.index_of(i, j)]).collect()
    };
    let (west, east) = (CellCoord { x: 0, z: 0 }, CellCoord { x: 1, z: 0 });
    assert_eq!(covers(west, 2), [[0, 0], [200, 0], [200, 0], [200, 0], [200, 1]]);
    assert_eq!(covers(east, 2), [[200, 1], [200, 1], [200, 1], [200, 1], [0, 0]]);
    // The caps are round: at z = 1 the line's own length, 2 to 6.
    assert_eq!(covers(west, 1), [[0, 0], [0, 0], [200, 0], [200, 0], [200, 1]]);
    assert_eq!(covers(west, 0), [[0, 0]; 5]);
    for (cell, tile) in &after {
        let before = TileFile { cover: tile.cover.clone(), ..tiles[cell].clone() };
        assert_eq!(*tile, before, "only its cover");
    }
    // What leaves every sample as it is writes nothing, and a stroke that isn't one is refused.
    assert!(stroke_cover(&after, &stroke, |_, cover| cover).expect("strokes").is_empty());
    let error =
        stroke_cover(&tiles, &Stroke { radius: 0.0, ..stroke }, |_, cover| cover).expect_err("refused");
    assert!(error.to_string().contains("stroke"), "{error}");
}
