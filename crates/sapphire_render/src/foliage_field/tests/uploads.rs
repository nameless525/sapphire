//! The plant buffer's ranges (M6 G2e): what an arrival, a removal and a growth write, and that the draws and the
//! plants they draw are the laid-out field's whatever the ranges.

use std::collections::BTreeMap;

use super::*;

const PLANT: u64 = size_of::<FieldInstance>() as u64;

/// What the next upload hands the queue, as byte offsets and lengths, into a GPU copy that isn't made again.
fn flushed(lists: &mut FieldLists) -> Vec<(u64, usize)> {
    let mut writes = Vec::new();
    lists.plants.flush(false, |offset, bytes| writes.push((offset, bytes.len())));
    writes
}

/// Each cell's chunks' first plants in the buffer, in the cells' order.
fn firsts(lists: &FieldLists) -> Vec<u32> {
    lists.cells.values().flat_map(|cell| cell.chunks.iter().map(|chunk| chunk.first)).collect()
}

/// Whether every chunk's range in the buffer holds its plants.
fn ranges_hold_their_plants(lists: &FieldLists) -> bool {
    let image = lists.plants.image();
    lists.cells.values().all(|cell| {
        (cell.chunks.iter()).all(|chunk| {
            image[chunk.first as usize..(chunk.first + chunk.count) as usize] == *cell.plants_of(chunk)
        })
    })
}

/// Three cells of a tree's chunk (2 plants) and a grass chunk (3), laid out and written.
fn three_cells() -> (FieldLists, Vec<FieldInstance>, Vec<Vec<FieldInstance>>) {
    let mut lists = lists(&[true, false], vec![kind(1), kind(1)]);
    let trees = chunk_plants(-0.5, -35.0, 2);
    let grass: Vec<Vec<FieldInstance>> = (0..3).map(|row| chunk_plants(0.5, -30.0 - row as f32, 3)).collect();
    for cell in [[0, 0], [1, 0], [2, 0]] {
        lists.place(cell, &[chunk(0, &trees), chunk(1, &grass[0])]).unwrap();
    }
    lists.settle();
    assert_eq!(flushed(&mut lists), [(0, 15 * PLANT as usize)], "laid out once and written whole");
    assert_eq!(lists.plants.capacity_bytes(), 32 * PLANT, "a quarter more than 15, to a power of two");
    assert_eq!(lists.repacks, 1);
    (lists, trees, grass)
}

#[test]
fn a_chunks_arrival_writes_its_own_plants_alone() {
    let (mut lists, trees, grass) = three_cells();
    let before = firsts(&lists);
    // The ring's next grass chunk in the middle cell, sent with the cell's others, between them.
    lists.place([1, 0], &[chunk(0, &trees), chunk(1, &grass[1]), chunk(1, &grass[0])]).unwrap();
    lists.settle();
    let middle = lists.cells[&[1, 0]].chunks.clone();
    let arrived = middle[1];
    assert_eq!(flushed(&mut lists), [(u64::from(arrived.first) * PLANT, 3 * PLANT as usize)]);
    // The cell's other chunks and every other cell's keep their ranges.
    assert_eq!((middle[0].first, middle[2].first), (before[2], before[3]));
    let firsts = firsts(&lists);
    assert_eq!([firsts[0], firsts[1], firsts[5], firsts[6]], [before[0], before[1], before[4], before[5]]);
    assert!(ranges_hold_their_plants(&lists));
    assert_eq!((lists.repacks, lists.plants.hole_bytes()), (1, 0), "no lay-out");

    // Arrivals in two cells in a frame: each its own range, and nothing for a cell sent again unchanged.
    lists.place([0, 0], &[chunk(0, &trees), chunk(1, &grass[0]), chunk(1, &grass[2])]).unwrap();
    lists.place([2, 0], &[chunk(0, &trees), chunk(1, &grass[0])]).unwrap();
    lists.place([2, 0], &[chunk(0, &trees), chunk(1, &grass[0]), chunk(1, &grass[1])]).unwrap();
    lists.settle();
    let (first, last) = (lists.cells[&[0, 0]].chunks[2].first, lists.cells[&[2, 0]].chunks[2].first);
    let writes = flushed(&mut lists);
    // Taken one after another past the top, the two meet, and go as one write.
    assert_eq!(last, first + 3);
    assert_eq!(writes, [(u64::from(first) * PLANT, 6 * PLANT as usize)]);
    assert!(ranges_hold_their_plants(&lists));
}

#[test]
fn a_cell_taken_out_writes_nothing_and_its_range_is_taken_again() {
    let (mut lists, trees, grass) = three_cells();
    let before = firsts(&lists);
    assert_eq!(lists.remove([1, 0]), Some(true));
    lists.settle();
    assert_eq!(flushed(&mut lists), [], "a cell taken out writes nothing");
    assert_eq!(lists.plants.hole_bytes(), 5 * PLANT, "its range is a hole");
    assert_eq!(firsts(&lists), [before[0], before[1], before[4], before[5]], "the others stay");
    // A cell its size takes the hole: its plants alone are written there.
    lists.place([5, 0], &[chunk(0, &trees), chunk(1, &grass[2])]).unwrap();
    lists.settle();
    assert_eq!(flushed(&mut lists), [(u64::from(before[2]) * PLANT, 5 * PLANT as usize)]);
    assert_eq!((lists.plants.hole_bytes(), lists.repacks), (0, 1));
    assert!(ranges_hold_their_plants(&lists));
    // The highest cell taken out lowers the top, and so leaves no hole.
    let top = lists.plants.image().len();
    assert_eq!(lists.remove([2, 0]), Some(true));
    assert_eq!((lists.plants.image().len(), lists.plants.hole_bytes()), (top - 5, 0));
}

#[test]
fn growth_lays_the_field_out_once_and_writes_it_whole() {
    let (mut lists, trees, grass) = three_cells();
    lists.begin();
    assert_eq!(lists.stats.repacks, 1, "the first lay-out's frame");
    // 15 plants in room for 32: four more cells' 20 don't fit, and the frame lays out every cell once.
    for (x, grass) in [(3, &grass[1]), (4, &grass[2]), (5, &grass[1]), (6, &grass[2])] {
        lists.place([x, 0], &[chunk(0, &trees), chunk(1, grass)]).unwrap();
    }
    assert!(lists.plants.full());
    // Settled first by the shadow plan's ask, as a frame's is: the frame's stats still count the lay-out.
    lists.settle();
    assert_eq!(lists.repacks, 2);
    lists.begin();
    assert_eq!(lists.stats.repacks, 1);
    lists.begin();
    assert_eq!(lists.stats.repacks, 0, "counted once");
    assert_eq!(flushed(&mut lists), [(0, 35 * PLANT as usize)], "one write, of the whole");
    // A quarter more than 35, to the next power of two.
    assert_eq!(lists.plants.capacity_bytes(), 64 * PLANT);
    // The layout before G2e: every cell one after another, in the cells' order.
    let laid_out: Vec<FieldInstance> =
        lists.cells.values().flat_map(|cell| cell.plants.iter().copied()).collect();
    assert_eq!(lists.plants.image(), laid_out);
    assert!(ranges_hold_their_plants(&lists));
    // A GPU copy made again is written whole, though nothing arrived.
    let mut writes = Vec::new();
    lists.plants.flush(true, |offset, bytes| writes.push((offset, bytes.len())));
    assert_eq!(writes, [(0, 35 * PLANT as usize)]);
}

#[test]
fn twin_chunks_keep_ranges_of_their_own() {
    // Two chunks of one cell with the same plants byte for byte: each takes a range; sent again swapped, both
    // keep theirs and nothing is written; sent with one dropped, its range is freed and still nothing is written.
    let mut lists = lists(&[true, false], vec![kind(1), kind(1)]);
    let (twin, other) = (chunk_plants(0.5, -30.0, 4), chunk_plants(-0.5, -35.0, 2));
    lists.place([0, 0], &[chunk(0, &other), chunk(1, &twin), chunk(1, &twin)]).unwrap();
    lists.settle();
    assert_eq!(flushed(&mut lists), [(0, 10 * PLANT as usize)]);
    assert_eq!(firsts(&lists), [0, 2, 6], "a range each");
    lists.place([0, 0], &[chunk(1, &twin), chunk(0, &other), chunk(1, &twin)]).unwrap();
    lists.settle();
    assert_eq!(flushed(&mut lists), [], "sent again swapped: nothing written");
    let swapped = firsts(&lists);
    assert_eq!((swapped[1], swapped[0].min(swapped[2]), swapped[0].max(swapped[2])), (0, 2, 6));
    assert!(ranges_hold_their_plants(&lists));
    lists.place([0, 0], &[chunk(0, &other), chunk(1, &twin)]).unwrap();
    lists.settle();
    assert_eq!(flushed(&mut lists), [], "one dropped: nothing written");
    assert_eq!(
        (lists.plants.image().len(), lists.plants.hole_bytes()),
        (10, 4 * PLANT),
        "one twin's range freed"
    );
    assert!(ranges_hold_their_plants(&lists));
}

#[test]
fn past_its_most_ranges_a_flush_writes_the_whole() {
    // Ranges that don't meet, each a write of its own: `MAX_WRITES` of them flush as they are; one more, and
    // the next flush writes the buffer whole, once.
    let plant = [FieldInstance::new(Vec3::ONE, 1, 2, 3, 4)];
    let mut buffer = PlantBuffer::default();
    buffer.lay_out(4 * plants::MAX_WRITES as u32);
    buffer.flush(false, |_, _| unreachable!("an empty lay-out writes nothing"));
    let mut writes = 0;
    for _ in 0..plants::MAX_WRITES {
        let at = buffer.take(2).expect("room");
        buffer.write(at, &plant);
    }
    buffer.flush(false, |_, bytes| writes += usize::from(bytes.len() == PLANT as usize));
    assert_eq!(writes, plants::MAX_WRITES);
    let mut whole = Vec::new();
    for _ in 0..=plants::MAX_WRITES {
        let at = buffer.take(2).expect("room");
        buffer.write(at, &plant);
    }
    buffer.flush(false, |offset, bytes| whole.push((offset, bytes.len())));
    assert_eq!(whole, [(0, 4 * plants::MAX_WRITES * PLANT as usize + 2 * PLANT as usize)]);
}

/// A small generator for the walk below: xorshift64.
struct Steps(u64);

impl Steps {
    fn below(&mut self, n: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % u64::from(n)) as u32
    }

    /// A chunk's plants: up to 24 of them (none at times), somewhere ahead of [`camera`].
    fn plants(&mut self) -> (u32, Vec<FieldInstance>) {
        let (x, z) = (self.below(30) as f32 - 15.0, -5.0 - self.below(60) as f32);
        let n = if self.below(8) == 0 { 0 } else { 1 + self.below(24) as usize };
        let tint = self.below(256) as u8;
        let plants =
            (0..n).map(|i| FieldInstance::new(Vec3::new(x + i as f32 * 0.25, 0.0, z), 0, 127, tint, 0));
        (self.below(3), plants.collect())
    }
}

/// A chunk of `plants`, a box of a point for none.
fn any_chunk(kind: u32, plants: &[FieldInstance]) -> FieldChunk<'_> {
    if plants.is_empty() {
        return FieldChunk {
            kind,
            roots_min: Vec3::ZERO,
            roots_max: Vec3::ZERO,
            instances: plants,
            far: false,
        };
    }
    chunk(kind, plants)
}

type Cells = BTreeMap<[i32; 2], Vec<(u32, Vec<FieldInstance>)>>;

fn place(lists: &mut FieldLists, coord: [i32; 2], chunks: &[(u32, Vec<FieldInstance>)]) {
    let chunks: Vec<FieldChunk<'_>> = chunks.iter().map(|(kind, plants)| any_chunk(*kind, plants)).collect();
    lists.place(coord, &chunks).unwrap();
}

/// Three kinds, the second casting none, each of two levels.
fn walk_lists() -> FieldLists {
    lists(&[true, false, true], vec![kind(2), kind(2), kind(2)])
}

#[test]
fn the_draws_and_their_plants_are_the_laid_out_fields_whatever_the_ranges() {
    // Cells placed, sent again with a chunk more or less (as the ring sends them) and taken out at random; at
    // each frame the draws and every draw's plants, in order, are those of a field that laid the same cells out
    // afresh (the layout before G2e), and the GPU's copy, written only as the uploads say, holds every chunk.
    // Seeds past 6 walk the eye back and forth with the time running and no cut, so chunks switch levels and
    // crossfade (M6 G2c): those are held to a twin sent the same cells and laid out afresh before every frame,
    // whose fades are ours.
    let (mut parted, mut frames, mut written, mut whole, mut faded) = (0, 0u32, 0u64, 0u64, 0u32);
    // `whole`: the bytes written whole (a lay-out's, or a copy made again).
    for seed in 1..=9u64 {
        let fades = seed > 6;
        let mut steps = Steps(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let (mut lists, mut cells, mut gpu) = (walk_lists(), Cells::new(), Vec::<u8>::new());
        let mut twin = walk_lists();
        for _ in 0..400 {
            let coord = [steps.below(5) as i32, steps.below(5) as i32];
            match (steps.below(10), cells.get_mut(&coord)) {
                (0..=4, Some(held)) => {
                    let at = steps.below(held.len() as u32 + 1) as usize;
                    if steps.below(2) == 0 || held.is_empty() {
                        held.insert(at, steps.plants());
                    } else {
                        held.remove(at.min(held.len() - 1));
                    }
                    place(&mut lists, coord, held);
                    place(&mut twin, coord, held);
                }
                (0..=7, _) => {
                    let held: Vec<_> = (0..1 + steps.below(4)).map(|_| steps.plants()).collect();
                    place(&mut lists, coord, &held);
                    place(&mut twin, coord, &held);
                    cells.insert(coord, held);
                }
                _ => {
                    assert_eq!(lists.remove(coord).is_some(), cells.remove(&coord).is_some());
                    twin.remove(coord);
                }
            }
            if steps.below(3) != 0 {
                continue;
            }
            // A frame: the uploads into the GPU's copy, made again (zeroed) where it grew.
            let frame = if fades {
                // The eye 0 to 40 m back and forth, the chunks 5 to 65 m ahead: across the first switch, at 40 m.
                let back = (i32::from(frames as u8 % 16) - 8).abs() as f32 * 5.0;
                let camera = CameraData::look_at(
                    Vec3::new(0.0, 2.0, back),
                    Vec3::new(0.0, 2.0, back - 1.0),
                    Vec3::Y,
                    1.0,
                    16.0 / 9.0,
                    0.1,
                );
                CullFrame { time: f64::from(frames) / 20.0, ..frame(&camera, FieldSettings::default()) }
            } else {
                CullFrame { cut: true, ..frame(&camera(), FieldSettings::default()) }
            };
            cull(&mut lists, &frame);
            faded += lists.stats.chunks_fading;
            let size = lists.plants.capacity_bytes() as usize;
            let made = gpu.len() < size;
            if made {
                gpu = vec![0; size];
            }
            lists.plants.flush(made, |offset, bytes| {
                gpu[offset as usize..offset as usize + bytes.len()].copy_from_slice(bytes);
                written += bytes.len() as u64;
                if offset == 0 && bytes.len() as u64 == u64::from(lists.stats.plants) * PLANT {
                    whole += bytes.len() as u64;
                }
            });
            assert!(ranges_hold_their_plants(&lists));
            for cell in lists.cells.values() {
                for chunk in &cell.chunks {
                    let range = chunk.first as usize * 16..(chunk.first + chunk.count) as usize * 16;
                    assert_eq!(
                        &gpu[range],
                        bytemuck::cast_slice::<_, u8>(cell.plants_of(chunk)),
                        "seed {seed}"
                    );
                }
            }
            // The same cells laid out afresh: anew, or (where fades carry from frame to frame) the twin.
            let mut fresh = walk_lists();
            let laid_out = if fades {
                twin.repack();
                &mut twin
            } else {
                for (&coord, held) in &cells {
                    place(&mut fresh, coord, held);
                }
                &mut fresh
            };
            cull(laid_out, &frame);
            let laid_out = &*laid_out;
            assert_eq!(lists.draws, laid_out.draws, "seed {seed}");
            let blocks = |lists: &FieldLists| -> Vec<FieldDrawBlock> {
                let runs_cleared = |block: &FieldDrawBlock| FieldDrawBlock {
                    first_run: 0,
                    run_count: 0,
                    buckets: 0,
                    ..*block
                };
                lists.blocks.iter().map(runs_cleared).collect()
            };
            assert_eq!(blocks(&lists), blocks(laid_out), "seed {seed}");
            let buffer = run_buffer(&lists);
            for draw in &lists.draws {
                let (block, other) =
                    (&lists.blocks[draw.block as usize], &laid_out.blocks[draw.block as usize]);
                for index in 0..draw.plants {
                    // Ours as the GPU's copy holds it, written only as the uploads said, found through the draw's
                    // table where it has one (M6 W28e) as by halving its runs.
                    let plant = plant_by_table(&buffer, block, index);
                    assert_eq!(
                        plant,
                        plant_of(&lists.runs, block, index),
                        "seed {seed}: plant {index} of {draw:?}"
                    );
                    let at = plant as usize * PLANT as usize;
                    let ours: FieldInstance = bytemuck::pod_read_unaligned(&gpu[at..at + PLANT as usize]);
                    let theirs = laid_out.plants.image()[plant_of(&laid_out.runs, other, index) as usize];
                    assert_eq!(ours, theirs, "seed {seed}: plant {index} of {draw:?}");
                }
            }
            // Ranges that don't meet part a draw's runs; ranges that came to meet merge them.
            parted += u32::from(lists.stats.runs != laid_out.stats.runs);
            frames += 1;
        }
    }
    // The walk exercised what it means to: frames, writes by range as well as whole, and runs parted.
    assert!(frames > 500, "{frames} frames");
    assert!(written > whole, "{written} bytes written, {whole} of them whole");
    assert!(parted > 0, "no frame's runs parted");
    assert!(faded > 100, "{faded} chunks faded");
}
