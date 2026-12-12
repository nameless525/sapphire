//! A zone's cells and the ring's grass on their way to the field, with cooked sets and kinds made here.

use sapphire_core::Name;
use sapphire_serialize::AssetId;
use sapphire_serialize::cooked::AlignedVec;
use sapphire_zone::foliage::{CookedFoliageKind, Foliage, FoliageModel, Placed, ScatterSet};

use super::*;

/// Kinds: a tree, then grass.
fn foliage() -> AlignedVec {
    let kind = |name: &str, model, grass| CookedFoliageKind {
        id: Name::new(name).as_u64(),
        name: name.to_owned(),
        model,
        grass,
        vine: false,
        impostor: None,
        shed: None,
        palettes: 0,
    };
    let mesh = AssetId::from_text("5b1f6c2e-9d0a-4f3b-8e7c-2a4d6b8c0e1f");
    let kinds =
        vec![kind("oak", FoliageModel::Tree(mesh), false), kind("tuft", FoliageModel::Cover(mesh), true)];
    Foliage { kinds, grass: String::new() }.to_cooked().unwrap()
}

/// Cell `coord`'s set on a 64 m grid: one tree in its first chunk.
fn set(coord: [i32; 2]) -> AlignedVec {
    let corner = coord.map(|value| value as f32 * 64.0);
    let instance = ScatterInstance::new([corner[0] + 1.0, 0.0, corner[1] + 1.0], 0, 0, 0, 0);
    ScatterSet::from_placed(coord, vec![Placed { kind: 0, id: 0, instance }]).to_cooked().unwrap()
}

/// `count` clumps of grass, kind 1, along one side of chunk `chunk`, a metre apart: in two of its quarters.
fn clumps(chunk: [i32; 2], count: usize) -> Vec<(u32, ScatterInstance)> {
    let corner = chunk.map(|value| value as f32 * 16.0);
    (0..count)
        .map(|at| (1, ScatterInstance::new([corner[0] + at as f32, 0.5, corner[1]], 0, 0, 0, 0)))
        .collect()
}

/// What a flush sent: each cell placed with its chunks' kinds and plants, and each taken out.
fn flush(cells: &mut FieldCells) -> Vec<(char, [i32; 2], Vec<u32>, usize)> {
    let mut sent = Vec::new();
    cells.flush(|change| match change {
        FieldChange::Place { coord, chunks, plants } => {
            assert!(chunks.iter().all(|chunk| chunk.plants.end <= plants.len()));
            let counted: usize = chunks.iter().map(|chunk| chunk.plants.len()).sum();
            assert_eq!(counted, plants.len(), "every plant in one chunk");
            sent.push(('+', coord, chunks.iter().map(|chunk| chunk.kind).collect(), plants.len()));
        }
        FieldChange::Remove { coord } => sent.push(('-', coord, Vec::new(), 0)),
    });
    sent
}

/// A cell's set goes whole at the next flush; the ring's grass goes with the cell its chunk lies in, the cell
/// sent again whole, and a cell holding only grass is sent all the same.
#[test]
fn a_cells_set_and_its_grass_go_together() {
    let mut cells = FieldCells::default();
    let kinds = foliage();
    cells.set_kinds(Some(Foliage::read(&kinds).unwrap()));
    let bytes = set([0, 0]);
    cells.place([0, 0], ScatterSet::read(&bytes).unwrap(), [0.0; 3]);
    assert_eq!(flush(&mut cells), [('+', [0, 0], vec![0], 1)]);
    assert!(cells.settled());
    cells.place_grass([0, 0], [1, 1], &clumps([1, 1], 3));
    cells.place_grass([1, 0], [4, 0], &clumps([4, 0], 2));
    assert_eq!(flush(&mut cells), [('+', [0, 0], vec![0, 1, 1], 4), ('+', [1, 0], vec![1, 1], 2)]);
    let stats = cells.stats();
    assert_eq!((stats.cells, stats.chunks, stats.plants, stats.grass_sent), (2, 5, 6, 2));
    assert_eq!((stats.grass_chunks, stats.grass_plants, stats.resident_kinds), (2, 5, 1));
    assert_eq!(flush(&mut cells), [], "nothing changed");
    assert_eq!(cells.stats().grass_sent, 0);
}

/// A grass chunk let go of leaves with its cell's next send; a cell with neither set nor grass left is taken
/// out; a set taken out leaves its cell's grass in the field.
#[test]
fn grass_and_sets_leave_alone_and_an_empty_cell_goes() {
    let mut cells = FieldCells::default();
    let bytes = set([0, 0]);
    cells.place([0, 0], ScatterSet::read(&bytes).unwrap(), [0.0; 3]);
    cells.place_grass([0, 0], [1, 1], &clumps([1, 1], 3));
    cells.place_grass([1, 0], [4, 0], &clumps([4, 0], 2));
    flush(&mut cells);
    cells.remove([0, 0]);
    cells.remove_grass([1, 0], [4, 0]);
    assert_eq!(flush(&mut cells), [('+', [0, 0], vec![1, 1], 3), ('-', [1, 0], vec![], 0)]);
    cells.remove_grass([0, 0], [1, 1]);
    cells.remove_grass([0, 0], [1, 1]);
    assert_eq!(flush(&mut cells), [('-', [0, 0], vec![], 0)]);
    assert_eq!(cells.stats().cells, 0);
}

/// A chunk the ring placed no grass in sends nothing, as most of a zone's are; placed empty where it held grass,
/// its cell goes again without it.
#[test]
fn a_chunk_without_grass_sends_nothing() {
    let mut cells = FieldCells::default();
    cells.place_grass([0, 0], [1, 1], &[]);
    assert_eq!(flush(&mut cells), [], "no cell to send");
    assert_eq!((cells.stats().grass_chunks, cells.stats().grass_sent), (0, 0));
    cells.place_grass([0, 0], [1, 1], &clumps([1, 1], 3));
    cells.place_grass([0, 0], [2, 1], &clumps([2, 1], 2));
    flush(&mut cells);
    cells.place_grass([0, 0], [1, 1], &[]);
    assert_eq!(flush(&mut cells), [('+', [0, 0], vec![1, 1], 2)]);
}

/// A clump's kinds group into a chunk each a quarter of the square, its box round their roots, whatever order they
/// came in and wherever the zone lies.
#[test]
fn a_grass_chunk_groups_its_clumps_by_kind_and_quarter() {
    for offset in [0.0f32, 1000.3] {
        let at = |x: f32, z: f32| ScatterInstance::new([offset + x, 0.5, offset + z], 0, 0, 0, 0);
        let mut plants = vec![(1, at(1.0, 1.0)), (0, at(15.0, 15.0)), (1, at(14.0, 2.0)), (1, at(3.0, 2.0))];
        plants.extend([(1, at(2.0, 13.0)), (1, at(1.0, 15.0)), (0, at(13.0, 14.0)), (1, at(9.0, 9.0))]);
        let mut cells = FieldCells::default();
        cells.place_grass([0, 0], [0, 0], &plants);
        let mut sent = Vec::new();
        cells.flush(|change| {
            if let FieldChange::Place { chunks, plants, .. } = change {
                sent = chunks.to_vec();
                assert_eq!(plants.len(), 8);
            }
        });
        let found: Vec<_> = sent.iter().map(|chunk| (chunk.kind, chunk.plants.clone())).collect();
        assert_eq!(found, [(0, 0..2), (1, 2..4), (1, 4..5), (1, 5..7), (1, 7..8)]);
        let box_of = |chunk: &CellChunk| (chunk.roots_min, chunk.roots_max);
        assert_eq!(box_of(&sent[1]), (at(1.0, 1.0).position, at(3.0, 2.0).position));
        assert_eq!(box_of(&sent[3]), (at(1.0, 13.0).position, at(2.0, 15.0).position));
        assert!(sent.iter().all(|chunk| {
            [0, 2].iter().all(|&axis| chunk.roots_max[axis] - chunk.roots_min[axis] <= 8.0)
        }));
    }
}

/// Kinds set again (a new renderer's field, which holds no cell) send every cell again; a zone leaving takes
/// every one out.
#[test]
fn kinds_set_again_send_every_cell_and_a_clear_takes_them_out() {
    let mut cells = FieldCells::default();
    let bytes = set([2, 0]);
    cells.place([2, 0], ScatterSet::read(&bytes).unwrap(), [0.0; 3]);
    cells.place_grass([0, 0], [0, 0], &clumps([0, 0], 1));
    flush(&mut cells);
    let kinds = foliage();
    cells.set_kinds(Some(Foliage::read(&kinds).unwrap()));
    assert_eq!(flush(&mut cells), [('+', [0, 0], vec![1], 1), ('+', [2, 0], vec![0], 1)]);
    cells.clear();
    assert_eq!(flush(&mut cells), [('-', [0, 0], vec![], 0), ('-', [2, 0], vec![], 0)]);
    assert!(cells.settled());
}
