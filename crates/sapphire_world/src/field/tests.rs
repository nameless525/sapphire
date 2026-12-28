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

/// The grass let go of whole leaves the sets, and takes out a cell that held grass alone.
#[test]
fn clearing_the_grass_keeps_the_sets() {
    let mut cells = FieldCells::default();
    let bytes = set([0, 0]);
    cells.place([0, 0], ScatterSet::read(&bytes).unwrap(), [0.0; 3]);
    cells.place_grass([0, 0], [1, 1], &clumps([1, 1], 3));
    cells.place_grass([1, 0], [4, 0], &clumps([4, 0], 2));
    flush(&mut cells);
    cells.clear_grass();
    assert_eq!(flush(&mut cells), [('+', [0, 0], vec![0], 1), ('-', [1, 0], vec![], 0)]);
    assert_eq!(cells.stats().grass_chunks, 0);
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
                assert_eq!(&plants[..2], &[at(15.0, 15.0), at(13.0, 14.0)]);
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

/// Cell `coord`'s set on a 64 m grid with three trees in two chunks, the first chunk's two out of their IDs' order,
/// and a clump of cover, which no far list holds.
fn grove(coord: [i32; 2]) -> AlignedVec {
    let corner = coord.map(|value| value as f32 * 64.0);
    let at = |x: f32, z: f32, yaw| ScatterInstance::new([corner[0] + x, 1.0, corner[1] + z], yaw, 7, 9, 0);
    let placed = vec![
        Placed { kind: 0, id: 30, instance: at(40.0, 2.0, 3) },
        Placed { kind: 0, id: 20, instance: at(2.0, 3.0, 2) },
        Placed { kind: 0, id: 10, instance: at(5.0, 1.0, 1) },
        Placed { kind: 1, id: 40, instance: at(6.0, 6.0, 4) },
    ];
    ScatterSet::from_placed(coord, placed).to_cooked().unwrap()
}

/// What a flush sent a cell: its chunks, with whether each is far, and its plants; `None` where it took it out.
type Sent = Option<(Vec<CellChunk>, Vec<ScatterInstance>)>;

/// What one flush sent each cell.
fn sent(cells: &mut FieldCells) -> BTreeMap<[i32; 2], Sent> {
    let mut sent = BTreeMap::new();
    cells.flush(|change| match change {
        FieldChange::Place { coord, chunks, plants } => {
            sent.insert(coord, Some((chunks.to_vec(), plants.to_vec())));
        }
        FieldChange::Remove { coord } => {
            sent.insert(coord, None);
        }
    });
    sent
}

/// A zone's far trees (M6 W16c) go to the field in each cell's place while its set isn't held, a chunk a kind of
/// the trees its set holds of a kind with an atlas, in the set's order; the set placed takes over at one flush, and
/// let go of, gives them back; a clear takes them out with the rest.
#[test]
fn a_cells_far_trees_stand_in_for_its_set_until_it_comes_and_after_it_goes() {
    let mut cells = FieldCells::default();
    let kinds = foliage();
    cells.set_kinds(Some(Foliage::read(&kinds).unwrap()));
    let (near, far) = (grove([0, 0]), grove([1, 0]));
    let sets = [ScatterSet::read(&near).unwrap(), ScatterSet::read(&far).unwrap()];
    let list = ScatterSet::far_trees(sets, |kind| kind == 0).unwrap().to_cooked().unwrap();
    let offset = [100.0, 0.0, -50.0];
    cells.place_far(ScatterSet::read(&list).unwrap(), 64.0, offset);
    let first = sent(&mut cells);
    assert_eq!(first.keys().copied().collect::<Vec<_>>(), [[0, 0], [1, 0]]);
    let (chunks, plants) = first[&[0, 0]].clone().expect("placed");
    assert_eq!(chunks.len(), 1, "one chunk a kind");
    assert!(chunks[0].far && chunks[0].kind == 0 && chunks[0].plants == (0..3));
    assert_eq!(cells.stats().far_trees, 6);
    assert_eq!(cells.stats().far_cells, 2);
    // The set takes over: its trees are the far chunk's, byte for byte and in order, and its cover comes too.
    cells.place([0, 0], ScatterSet::read(&near).unwrap(), offset);
    assert!(cells.holds_set([0, 0]));
    let over = sent(&mut cells);
    assert_eq!(over.keys().copied().collect::<Vec<_>>(), [[0, 0]], "only the cell that changed");
    let (own, own_plants) = over[&[0, 0]].clone().expect("placed");
    assert!(own.iter().all(|chunk| !chunk.far));
    let trees: Vec<ScatterInstance> = (own.iter().filter(|chunk| chunk.kind == 0))
        .flat_map(|chunk| own_plants[chunk.plants.clone()].iter().copied())
        .collect();
    assert_eq!(trees, plants);
    assert_eq!(cells.stats().far_cells, 1);
    // A new far list keeps its fallback current without resending the near set.
    cells.place_far(ScatterSet::read(&list).unwrap(), 64.0, offset);
    assert!(!sent(&mut cells).contains_key(&[0, 0]));
    // Let go of, it gives them back.
    cells.remove([0, 0]);
    let back = sent(&mut cells);
    assert_eq!(back[&[0, 0]], Some((chunks, plants)));
    cells.clear();
    let gone = sent(&mut cells);
    assert_eq!(gone, BTreeMap::from([([0, 0], None), ([1, 0], None)]));
    assert_eq!(cells.stats().far_trees, 0);
}

/// Far trees placed again replace the last: a cell that no longer has any is taken out, unless it holds its set.
#[test]
fn far_trees_placed_again_replace_the_last() {
    let mut cells = FieldCells::default();
    let (near, far) = (grove([0, 0]), grove([1, 0]));
    let both = [ScatterSet::read(&near).unwrap(), ScatterSet::read(&far).unwrap()];
    let list = ScatterSet::far_trees(both, |kind| kind == 0).unwrap().to_cooked().unwrap();
    cells.place_far(ScatterSet::read(&list).unwrap(), 64.0, [0.0; 3]);
    sent(&mut cells);
    let one = ScatterSet::far_trees([ScatterSet::read(&near).unwrap()], |kind| kind == 0).unwrap();
    let one = one.to_cooked().unwrap();
    cells.place_far(ScatterSet::read(&one).unwrap(), 64.0, [0.0; 3]);
    let again = sent(&mut cells);
    assert_eq!(again[&[1, 0]], None, "its far trees gone, the cell goes");
    assert!(again[&[0, 0]].as_ref().is_some_and(|(chunks, _)| chunks.iter().all(|chunk| chunk.far)));
}

#[test]
fn a_clear_cancels_unsent_chunks_and_removes_only_delivered_cells() {
    let mut cells = FieldCells::default();
    let add = |cells: &mut FieldCells, x| cells.place_grass([x, 0], [x, 0], &clumps([x, 0], 2));
    add(&mut cells, 0);
    add(&mut cells, 0);
    flush(&mut cells);
    assert_eq!(cells.stats().grass_sent, 1);
    add(&mut cells, 1);
    cells.clear();
    add(&mut cells, 0);
    cells.clear();
    assert_eq!(flush(&mut cells), [('-', [0, 0], vec![], 0)]);
    assert_eq!(cells.stats().grass_sent, 0);
    add(&mut cells, 1);
    cells.remove_grass([1, 0], [1, 0]);
    assert!(flush(&mut cells).is_empty());
    assert_eq!(cells.stats().grass_sent, 0);
}
