//! A zone's cells on their way to the field, with cooked sets and kinds made here.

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
    };
    let mesh = AssetId::from_text("5b1f6c2e-9d0a-4f3b-8e7c-2a4d6b8c0e1f");
    let kinds =
        vec![kind("oak", FoliageModel::Tree(mesh), false), kind("tuft", FoliageModel::Cover(mesh), true)];
    Foliage { kinds, grass: String::new() }.to_cooked().unwrap()
}

/// Cell `coord`'s set on a 64 m grid: one tree in its first chunk, and a clump of grass in each of `grass`
/// chunks along its diagonal.
fn set(coord: [i32; 2], grass: i32) -> AlignedVec {
    let corner = coord.map(|value| value as f32 * 64.0);
    let at = |chunk: i32| [corner[0] + chunk as f32 * 16.0 + 1.0, 0.0, corner[1] + chunk as f32 * 16.0 + 1.0];
    let plant = |kind, id, chunk| Placed { kind, id, instance: ScatterInstance::new(at(chunk), 0, 0, 0, 0) };
    let mut placed = vec![plant(0, 0, 0)];
    placed.extend((0..grass).map(|chunk| plant(1, 1 + chunk as u64, chunk % 4)));
    ScatterSet::from_placed(coord, placed).to_cooked().unwrap()
}

/// What a flush sent: each cell placed with its chunks' kinds, and each taken out.
fn flush(cells: &mut FieldCells, budget: u32) -> Vec<(char, [i32; 2], Vec<u32>)> {
    let mut sent = Vec::new();
    cells.flush(budget, |change| match change {
        FieldChange::Place { coord, chunks, plants } => {
            assert!(chunks.iter().all(|chunk| chunk.plants.end <= plants.len()));
            sent.push(('+', coord, chunks.iter().map(|chunk| chunk.kind).collect()));
        }
        FieldChange::Remove { coord } => sent.push(('-', coord, Vec::new())),
    });
    sent
}

#[test]
fn trees_go_at_once_and_grass_within_the_budget_none_lost() {
    let kinds = foliage();
    let mut cells = FieldCells::default();
    cells.set_kinds(Some(Foliage::read(&kinds).unwrap()));
    assert_eq!(cells.stats().resident_kinds, 0, "counted at the flush");
    // Four grass chunks in the first cell, and four in the second: 8 over a budget of 3 a frame.
    let (a, b) = (set([0, 0], 4), set([1, 0], 4));
    cells.place([0, 0], ScatterSet::read(&a).unwrap(), [0.0; 3]);
    cells.place([1, 0], ScatterSet::read(&b).unwrap(), [0.0; 3]);
    let first = flush(&mut cells, 3);
    assert_eq!(first, vec![('+', [0, 0], vec![0, 1, 1, 1]), ('+', [1, 0], vec![0])], "the trees at once");
    let stats = cells.stats();
    assert_eq!((stats.grass_sent, stats.grass_queued, stats.placed), (3, 5, 2));
    assert_eq!((stats.cells, stats.chunks, stats.plants, stats.bytes), (2, 10, 10, 160));
    assert_eq!(stats.resident_kinds, 1, "the tree");
    let second = flush(&mut cells, 3);
    assert_eq!(second, vec![('+', [0, 0], vec![0, 1, 1, 1, 1]), ('+', [1, 0], vec![0, 1, 1])]);
    let third = flush(&mut cells, 3);
    assert_eq!(third, vec![('+', [1, 0], vec![0, 1, 1, 1, 1])]);
    assert_eq!(cells.stats().grass_queued, 0);
    assert!(flush(&mut cells, 3).is_empty(), "nothing left: every chunk went");
}

#[test]
fn a_cell_taken_out_leaves_with_its_queued_grass() {
    let kinds = foliage();
    let mut cells = FieldCells::default();
    cells.set_kinds(Some(Foliage::read(&kinds).unwrap()));
    let a = set([0, 0], 6);
    cells.place([0, 0], ScatterSet::read(&a).unwrap(), [0.0; 3]);
    flush(&mut cells, 2);
    cells.remove([0, 0]);
    assert_eq!(flush(&mut cells, 2), vec![('-', [0, 0], Vec::new())]);
    assert_eq!(cells.stats().grass_queued, 0);
    assert_eq!(cells.stats().cells, 0);
    // Placed and taken out before a flush: the field is told to drop it, which holds nothing of it.
    cells.place([0, 0], ScatterSet::read(&a).unwrap(), [0.0; 3]);
    cells.remove([0, 0]);
    assert_eq!(flush(&mut cells, 2), vec![('-', [0, 0], Vec::new())]);
    // A zone leaving takes every cell out.
    cells.place([2, 2], ScatterSet::read(&a).unwrap(), [0.0; 3]);
    flush(&mut cells, 8);
    cells.clear();
    assert_eq!(flush(&mut cells, 8), vec![('-', [2, 2], Vec::new())]);
}

/// Kinds set again (a new renderer's field, which holds no cell) send every cell again, grass in the budget.
#[test]
fn kinds_set_again_send_every_cell_again() {
    let kinds = foliage();
    let mut cells = FieldCells::default();
    let a = set([0, 0], 3);
    // Placed before the kinds are known: nothing is grass yet.
    cells.place([0, 0], ScatterSet::read(&a).unwrap(), [0.0; 3]);
    assert_eq!(flush(&mut cells, 1), vec![('+', [0, 0], vec![0, 1, 1, 1])]);
    cells.set_kinds(Some(Foliage::read(&kinds).unwrap()));
    assert_eq!(flush(&mut cells, 1), vec![('+', [0, 0], vec![0, 1])]);
    assert_eq!(cells.stats().grass_queued, 2);
}

#[test]
fn without_kinds_nothing_is_grass() {
    let mut cells = FieldCells::default();
    let a = set([0, 0], 3);
    cells.place([0, 0], ScatterSet::read(&a).unwrap(), [0.0; 3]);
    assert_eq!(flush(&mut cells, 0), vec![('+', [0, 0], vec![0, 1, 1, 1])]);
}
