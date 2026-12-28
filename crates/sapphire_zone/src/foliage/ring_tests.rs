//! Grass placed about the camera (M6 W15a): chunks the same on any thread count and however they're reached,
//! the cover's density and layer, and no grass in a cooked set.

use std::collections::BTreeSet;

use super::tests::{cells_of, ground, grove};
use super::*;
use crate::grid::Grid;
use crate::terrain::{Control, TerrainTile, TileFile};

/// A plant as comparable bits.
type Bits = (u32, u64, [u32; 3], u32);

fn bits(plant: &Placed) -> Bits {
    (plant.kind, plant.id, plant.instance.position.map(f32::to_bits), plant.instance.packed)
}

/// The chunks over the grove's layers.
fn chunks() -> Vec<[i32; 2]> {
    (-3..3).flat_map(|z| (-3..3).map(move |x| [x, z])).collect()
}

/// Chunk `chunk` of `foliage` on `cover`, judged by what its rules placed round it.
fn chunk_on(foliage: &FoliageDocument, cover: &impl Cover, chunk: [i32; 2]) -> Vec<Placed> {
    thinned_on(foliage, cover, chunk, 1.0)
}

/// [`chunk_on`], of `share` of the grass.
fn thinned_on(foliage: &FoliageDocument, cover: &impl Cover, chunk: [i32; 2], share: f32) -> Vec<Placed> {
    let region = chunk_region(chunk);
    let near = place_rules(foliage, &ground, &Surroundings::default(), region.grown(grass_reach(foliage)));
    let mut out = vec![Placed { kind: 9, id: 9, instance: ScatterInstance::new([0.0; 3], 0, 0, 0, 0) }];
    place_grass_chunk(foliage, &ground, cover, &Surroundings::default(), chunk, share, &near, &mut out);
    out
}

/// M6 G11: a tier that grows half the grass (Mobile-Low) grows half of each cover's, every clump one the whole
/// grows, standing and looking as it does there, on a terrain and off one.
#[test]
fn a_thinner_tiers_grass_is_a_share_of_the_whole() {
    let grove = grove();
    let bytes = banded_tile().to_cooked().expect("writes");
    let cover = TileCover::new(32.0, [TerrainTile::read(&bytes).expect("reads")]);
    let all = |cover: &dyn Fn([i32; 2]) -> Vec<Placed>| -> BTreeSet<Bits> {
        chunks().into_iter().flat_map(|chunk| cover(chunk).iter().map(bits).collect::<Vec<_>>()).collect()
    };
    for (whole, half) in [
        (all(&|chunk| chunk_on(&grove, &NoCover, chunk)), all(&|at| thinned_on(&grove, &NoCover, at, 0.5))),
        (all(&|chunk| chunk_on(&grove, &cover, chunk)), all(&|at| thinned_on(&grove, &cover, at, 0.5))),
    ] {
        assert!(half.is_subset(&whole), "a clump the whole doesn't grow");
        let share = half.len() as f32 / whole.len() as f32;
        assert!(whole.len() > 500 && (0.42..0.58).contains(&share), "{share} of {}", whole.len());
    }
}

/// The row's proof: a ring's chunks placed byte for byte the same on one thread, on two and on as many as the
/// machine has, each chunk's on whichever thread takes it; and a chunk the same as the whole meadow placed at
/// once cut to its square, so a chunk is the same however it's reached.
#[test]
fn a_chunk_is_the_same_on_any_thread_count_and_however_its_reached() {
    let grove = grove();
    let chunks = chunks();
    let on_threads = |threads: usize| -> Vec<Vec<Bits>> {
        let mut made: Vec<(usize, Vec<Bits>)> = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..threads)
                .map(|worker| {
                    let (grove, chunks) = (&grove, &chunks);
                    scope.spawn(move || {
                        let mine = chunks.iter().enumerate().filter(|(index, _)| index % threads == worker);
                        mine.map(|(index, &chunk)| {
                            (index, chunk_on(grove, &NoCover, chunk).iter().map(bits).collect())
                        })
                        .collect::<Vec<_>>()
                    })
                })
                .collect();
            workers.into_iter().flat_map(|worker| worker.join().expect("a worker")).collect()
        });
        made.sort_by_key(|(index, _)| *index);
        made.into_iter().map(|(_, plants)| plants).collect()
    };
    let many = std::thread::available_parallelism().map_or(4, std::num::NonZero::get).max(3);
    let one = on_threads(1);
    assert_eq!(one, on_threads(2), "two threads");
    assert_eq!(one, on_threads(many), "{many} threads");
    let clumps: usize = one.iter().map(Vec::len).sum();
    assert!(clumps > 500, "{clumps} clumps");
    assert!(
        one.iter().flatten().all(|plant| plant.0 == 2),
        "only the grass's kind, nothing left from before"
    );

    // The whole meadow at once, then cut into the chunks: the same plants, chunk by chunk.
    let around = Surroundings::default();
    let whole = Region { min: [-48.0, -48.0], max: [48.0, 48.0] };
    let near = place_rules(&grove, &ground, &around, whole.grown(grass_reach(&grove)));
    let mut all = Vec::new();
    place_grass(&grove, 0, &ground, &NoCover, &around, whole, 1.0, &near, &mut all);
    for (chunk, placed) in chunks.iter().zip(&one) {
        let region = chunk_region(*chunk);
        let cut: Vec<Bits> = (all.iter())
            .filter(|plant| region.holds(plant.instance.position[0], plant.instance.position[2]))
            .map(bits)
            .collect();
        assert_eq!(&cut, placed, "chunk {chunk:?}");
    }
}

/// A cooked set holds a cell's rules' plants and no grass: grass is placed once, at run time.
#[test]
fn a_cooked_set_holds_no_grass() {
    let grove = grove();
    let grid = Grid { cell_size: 32.0 };
    let clump = grove.kind_index("clump").expect("grass") as u32;
    for cell in cells_of(&grove, grid) {
        let set = scatter_set(&grove, &ground, &Surroundings::default(), grid, cell, None).expect("places");
        assert!(set.runs.iter().all(|run| run.kind != clump), "grass in cell {cell:?}");
    }
}

/// A hand-made tile over the meadow's cell (−1, −1) of a 32 m grid, its cover in four bands along X: the
/// meadow's layer whole, bare, the wood's layer whole, and the meadow's at half.
fn banded_tile() -> TerrainTile {
    let side = 33;
    let mut file = TileFile::filled(side, Control::default(), [255; 4], 0, [0, 0]);
    for j in 0..side {
        for i in 0..side {
            file.cover[(j * side + i) as usize] = match i {
                0..8 => [255, 1],
                8..16 => [0, 1],
                16..24 => [255, 0],
                _ => [128, 1],
            };
        }
    }
    TerrainTile::of(CellCoord { x: -1, z: -1 }, file, 1, [0.0, 1.0], None)
}

/// Where a terrain is, its cover says how dense grass grows and of which layer, in place of the layers'
/// outlines; where none is, the outlines say. Lower density keeps a share of what full keeps, never another plant.
#[test]
fn the_cover_sets_grass_density_and_layer_where_a_terrain_is() {
    let grove = grove();
    let mut origin = banded_tile();
    origin.coord = [0, 0];
    let bytes = origin.to_cooked().unwrap();
    let cover = TileCover::new(32.0, [TerrainTile::read(&bytes).unwrap()]);
    assert!(cover.at(0.0, 0.0).is_some());
    assert_eq!(cover.at(f32::NAN, 0.0), None);
    assert_eq!(cover.at(0.0, f32::INFINITY), None);
    let bytes = banded_tile().to_cooked().expect("writes");
    let tile = TerrainTile::read(&bytes).expect("reads");
    let cover = TileCover::new(32.0, [tile]);
    assert_eq!(cover.at(-31.6, -10.0), Some([255, 1]));
    assert_eq!(cover.at(-0.2, -0.2), Some([128, 1]), "the nearest sample, the tile's last");
    assert_eq!(cover.at(-33.0, -10.0), None, "no tile there");
    let (mut bare, mut covered) = (BTreeSet::new(), BTreeSet::new());
    for chunk in chunks() {
        bare.extend(chunk_on(&grove, &NoCover, chunk).iter().map(bits));
        covered.extend(chunk_on(&grove, &cover, chunk).iter().map(bits));
    }
    let x_of = |plant: &Bits| f32::from_bits(plant.2[0]);
    let z_of = |plant: &Bits| f32::from_bits(plant.2[2]);
    // Half a metre in from each band's edge, where the nearest sample is the band's own.
    let band = |set: &BTreeSet<Bits>, low: f32, high: f32| -> BTreeSet<Bits> {
        (set.iter())
            .filter(|plant| (low + 0.5..high - 0.5).contains(&x_of(plant)))
            .filter(|plant| (-31.5..-0.5).contains(&z_of(plant)))
            .copied()
            .collect()
    };
    let full = band(&bare, -32.0, -24.0);
    assert!(full.len() > 30, "{} clumps", full.len());
    assert_eq!(band(&covered, -32.0, -24.0), full, "the meadow's layer whole: as its outlines place");
    assert!(band(&covered, -24.0, -16.0).is_empty(), "bare");
    assert!(band(&covered, -16.0, -8.0).is_empty(), "the wood's layer, which the grass isn't on");
    let (all, half) = (band(&bare, -8.0, 0.0), band(&covered, -8.0, 0.0));
    assert!(half.is_subset(&all), "half keeps only what full does");
    assert!(half.len() * 4 > all.len() && half.len() * 4 < all.len() * 3, "{} of {}", half.len(), all.len());
    let off_tile = |set: &BTreeSet<Bits>| -> BTreeSet<Bits> {
        set.iter().filter(|plant| x_of(plant) < -32.0 || z_of(plant) < -32.0).copied().collect()
    };
    assert!(!off_tile(&bare).is_empty());
    assert_eq!(off_tile(&covered), off_tile(&bare), "off the terrain, the outlines");
}

/// The grove's grass chunks' bytes, pinned: placement is integer hashing and correctly rounded arithmetic, so
/// every architecture's CI must place these (the row: byte-identical across machines).
#[test]
fn the_groves_grass_is_the_same_bytes_on_every_architecture() {
    let grove = grove();
    let mut digest = xxhash_rust::xxh3::Xxh3::new();
    for chunk in chunks() {
        for plant in chunk_on(&grove, &NoCover, chunk) {
            digest.update(&plant.id.to_le_bytes());
            digest.update(bytemuck::bytes_of(&plant.instance));
        }
    }
    assert_eq!(digest.digest(), 0x038c_f8c2_d498_db0c, "if placement changed on purpose, pin this");
}

#[test]
fn a_ramp_keeps_its_slope_at_an_edge_or_hole() {
    let ramp = |x: f32, z: f32| ((0.0..=4.0).contains(&x) && x != 3.0).then_some(x + z);
    for x in [0.0, 1.0, 2.0] {
        assert_eq!(terrain_point(1.0, ramp, x, 0.0).unwrap().normal, [-2.0, 2.0, -2.0]);
    }
    assert_eq!(terrain_point(1.0, ramp, 4.0, 0.0).unwrap().normal, [0.0, 2.0, -2.0]);
}

fn dense_grass() -> FoliageDocument {
    let mut foliage = grove();
    foliage.rules.clear();
    let grass = &mut foliage.grass[0];
    grass.cluster = None;
    grass.avoid.clear();
    grass.per_m2 = MAX_GRASS_PER_M2;
    foliage.check().expect("dense grass");
    foliage
}

fn dense_chunk(foliage: &FoliageDocument, x: i32, share: f32) -> Vec<Placed> {
    let mut out = vec![];
    place_grass_chunk(
        foliage,
        &flat_ground,
        &full_cover,
        &Surroundings::default(),
        [x, 0],
        share,
        &[],
        &mut out,
    );
    out
}

fn flat_ground(_: f32, _: f32) -> Option<GroundPoint> {
    Some(GroundPoint { height: 0.0, normal: [0.0, 1.0, 0.0] })
}

fn full_cover(_: f32, _: f32) -> Option<[u8; 2]> {
    Some([255, 1])
}

#[test]
fn grass_rounded_onto_a_chunk_boundary_is_placed_once() {
    let mut foliage = dense_grass();
    for density in [64.0, 37.0, 0.01] {
        foliage.grass[0].per_m2 = density;
        for x in [192, -900, 900] {
            let region = Region { min: chunk_region([x, 0]).min, max: chunk_region([x + 1, 0]).max };
            let mut all = vec![];
            place_grass(
                &foliage,
                0,
                &flat_ground,
                &full_cover,
                &Surroundings::default(),
                region,
                1.0,
                &[],
                &mut all,
            );
            let mut split = dense_chunk(&foliage, x, 1.0);
            split.extend(dense_chunk(&foliage, x + 1, 1.0));
            assert_eq!(split.iter().map(|p| p.id).collect::<BTreeSet<_>>().len(), split.len());
            split.sort_unstable_by_key(|p| p.id);
            all.sort_unstable_by_key(|p| p.id);
            assert_eq!(all.len(), split.len());
            assert!(all.iter().map(bits).eq(split.iter().map(bits)));
        }
    }
}

#[test]
fn grass_tiers_remain_nested_at_the_chunk_cap() {
    let mut foliage = dense_grass();
    let rule = foliage.grass.pop().expect("one rule");
    for index in 1..=5 {
        foliage.grass.push(GrassRule { name: format!("patch{index}"), ..rule.clone() });
        if index < 4 {
            continue;
        }
        foliage.check().expect("dense rules");
        let mut previous = dense_chunk(&foliage, 0, 1.0).iter().map(bits).collect::<BTreeSet<_>>();
        assert!(previous.len() <= MAX_CHUNK_CLUMPS);
        if index == 5 {
            assert_eq!(previous.len(), MAX_CHUNK_CLUMPS);
        }
        for share in [0.75, 0.5, 0.25] {
            let current = dense_chunk(&foliage, 0, share).iter().map(bits).collect::<BTreeSet<_>>();
            assert!(current.is_subset(&previous) && current.len() < previous.len());
            previous = current;
        }
    }
}
