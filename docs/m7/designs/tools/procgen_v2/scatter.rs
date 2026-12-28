//! P9 cook worker for generated trees, rocks and shrubs. Authored landmark
//! placement uses the separate wide-radius pass. Keep the reference's 16-cell
//! halo, exact conflict radii, global priorities, synchronous rounds and refusals.
//!
//! Orient each actual conflict once, higher priority to lower. An undecided
//! candidate cannot have an accepted *lower* neighbour. At that neighbour's
//! acceptance the candidate was already undecided and would have blocked it.
//! Hence only incoming arcs can settle or block the candidate. Store one plane
//! of destination bits per possible offset. Shifting the known accept and wait
//! masks along the arcs evaluates a synchronous round for 96 cells at once.
//! This argument requires initially empty or undecided cells, no pre-accepts.

use super::*;

const WIDTH: usize = P9_PAD;
const REACH: usize = 2;
const PAGE_BITS: u128 = (u64::MAX as u128) << P9_HALO;
const KNOWN: u128 = ((1 << (WIDTH - 2 * REACH)) - 1) << REACH;
const _: () = assert!(P9_SOLVER_RADIUS_Q8[P9_CLASS_ROCK as usize] <= P9_CELL_Q8 as i64);
const _: () = assert!(P9_SOLVER_RADIUS_Q8[P9_CLASS_SHRUB as usize] <= P9_CELL_Q8 as i64);

type Row = [HashGridCell8; WIDTH];
type Bits = [u128; WIDTH];
type Arcs = [u128; 24];

struct Scatter {
    rows: [Row; REACH + 1],
    trees: [u128; REACH + 1],
    incoming: Vec<Arcs>,
    waiting: [u128; WIDTH],
    accepted: [u128; WIDTH],
    next: [u128; WIDTH],
    wins: [u128; WIDTH],
    output: P9Outputs,
}

impl Scatter {
    fn new() -> Self {
        Self {
            rows: [[HashGridCell8::default(); WIDTH]; REACH + 1],
            trees: [0; REACH + 1],
            incoming: vec![[0; 24]; WIDTH],
            waiting: [0; WIDTH],
            accepted: [0; WIDTH],
            next: [0; WIDTH],
            wins: [0; WIDTH],
            output: P9Outputs::new(),
        }
    }

    fn bytes(&self) -> usize {
        size_of::<Self>() + self.incoming.capacity() * size_of::<Arcs>() + self.output.bytes()
    }

    // Within a row, only earlier cells. Between rows, only the two previous
    // rows. At separation >= 2 at least one end must be a tree (even the
    // nearest pair in those two cells is 1,025 Q8 units apart).
    fn build(&mut self, origin: [i32; 2], sample: impl Fn(i32, i32) -> HashGridCell8) -> usize {
        let mut tests = 0;
        self.incoming.fill([0; 24]);
        self.accepted.fill(0);
        for y in 0..WIDTH {
            let gy = origin[1] + y as i32;
            let row = y % 3;
            self.trees[row] = 0;
            self.waiting[y] = 0;
            for x in 0..WIDTH {
                let gx = origin[0] + x as i32;
                let c = sample(gx, gy);
                if p9_cell_state(c) != P9_STATE_UNDECIDED {
                    continue;
                }
                let tree = p9_cell_class(c) == P9_CLASS_TREE;
                let bit = 1u128 << x;
                let outer = (bit << 2) | (bit >> 2);
                let near = (bit << 1) | bit | (bit >> 1);
                for ny in y.saturating_sub(2)..=y {
                    let prev = ny % 3;
                    let large = if tree { u128::MAX } else { self.trees[prev] };
                    let small = if ny + 2 == y { 0 } else { near };
                    let mut bits = self.waiting[ny] & (small | (large & (near | outer)));
                    while bits != 0 {
                        let nx = bits.trailing_zeros() as usize;
                        bits &= bits - 1;
                        let n = self.rows[prev][nx];
                        let dx = nx as i32 - x as i32;
                        let dy = ny as i32 - y as i32;
                        tests += 1;
                        if p9_conflicts(c, n, [dx, dy]) {
                            let d = (12 + dy * 5 + dx) as usize;
                            if p9_cell_prio(n, gx + dx, gy + dy) > p9_cell_prio(c, gx, gy) {
                                self.incoming[y][d] |= bit;
                            } else {
                                self.incoming[ny][23 - d] |= 1 << nx;
                            }
                        }
                    }
                }
                self.rows[row][x] = c;
                self.waiting[y] |= bit;
                if tree {
                    self.trees[row] |= bit;
                }
            }
        }
        tests
    }

    #[inline(always)]
    fn pull(&self, y: usize, accepted: &Bits, waiting: &Bits) -> (u128, u128) {
        let mut lose = 0;
        let mut block = 0;
        // Slots 0..12 are predecessors in row-major order. Skip the
        // centre. Slots 12..24 are successors. Off-window bits never
        // acquire edges and cannot certify acceptance on the rim.
        let edges = &self.incoming[y];
        for ny in y.saturating_sub(2)..=(y + 2).min(WIDTH - 1) {
            let off = 5 * (ny + 2 - y) - usize::from(ny > y);
            let (a, w) = (accepted[ny], waiting[ny]);
            lose |= (a << 2) & edges[off] | (a << 1) & edges[off + 1];
            block |= (w << 2) & edges[off] | (w << 1) & edges[off + 1];
            if ny != y {
                lose |= a & edges[off + 2];
                block |= w & edges[off + 2];
            }
            let r = off + 3 - usize::from(ny == y);
            lose |= (a >> 1) & edges[r] | (a >> 2) & edges[r + 1];
            block |= (w >> 1) & edges[r] | (w >> 2) & edges[r + 1];
        }
        (lose, block)
    }

    fn solve(&mut self) -> Result<usize, P9Error> {
        let mut rounds = 0;
        loop {
            let mut any = false;
            for y in 0..WIDTH {
                let candidates = self.waiting[y];
                if candidates == 0 {
                    continue;
                }
                let (lose, mut block) = self.pull(y, &self.accepted, &self.waiting);
                block |= if (2..WIDTH - 2).contains(&y) {
                    !KNOWN
                } else {
                    u128::MAX
                };
                self.wins[y] = candidates & !(lose | block);
                self.next[y] = candidates & block & !lose;
                any |= self.next[y] != candidates;
            }
            if !any {
                break;
            }
            rounds += 1;
            for y in 0..WIDTH {
                if self.waiting[y] != 0 {
                    self.accepted[y] |= self.wins[y];
                    self.waiting[y] = self.next[y];
                }
            }
        }
        let undecided = self.waiting[P9_HALO..P9_HALO + P9_PAGE]
            .iter()
            .map(|&bits| (bits & PAGE_BITS).count_ones())
            .sum();
        if undecided == 0 {
            Ok(rounds)
        } else {
            Err(P9Error::HaloTooSmall { undecided })
        }
    }

    fn run(&mut self, page: [i32; 2], seed: u64) -> Result<(usize, usize), P9Error> {
        let key = [seed as u32, (seed >> 32) as u32];
        let origin = page.map(|p| p * P9_PAGE as i32 - P9_HALO as i32);
        let pairs = self.build(origin, |gx, gy| {
            let mask =
                [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(dx, dy)| p9_mask_at(2 * gx + dx, 2 * gy + dy));
            p9_synth_cell_candidate(mask, gx, gy, key)
        });
        let rounds = self.solve()?;
        self.pack(origin, key)?;
        Ok((pairs, rounds))
    }

    fn from_mask(&mut self, origin: [i32; 2], key: [u32; 2], mask: &Bits) -> Result<(), P9Error> {
        self.build(origin, |gx, gy| {
            let (x, y) = ((gx - origin[0]) as usize, (gy - origin[1]) as usize);
            if mask[y] & (1 << x) != 0 {
                sample(key, gx, gy)
            } else {
                HashGridCell8::default()
            }
        });
        self.solve()?;
        self.pack(origin, key)
    }

    fn pack(&mut self, origin: [i32; 2], key: [u32; 2]) -> Result<(), P9Error> {
        // Counter sampling exactly recovers only the accepted candidates.
        // The four masks already passed and never enter the random counter.
        self.output.pack_outputs(|idx| {
            let (x, y) = (idx % WIDTH, idx / WIDTH);
            if self.accepted[y] & (1 << x) == 0 {
                return HashGridCell8::default();
            }
            let (gx, gy) = (origin[0] + x as i32, origin[1] + y as i32);
            let mut c = p9_synth_cell_candidate([BiomeMask2::default(); 4], gx, gy, key);
            c.class_state = p9_cell_class(c) | (P9_STATE_ACCEPTED << 4);
            c
        })?;
        Ok(())
    }
}

fn compare(
    v2: &mut P9V2Buffers,
    sparse: &mut Scatter,
    page: [i32; 2],
    seed: u64,
) -> Result<(usize, usize), P9Error> {
    v2.load_page(page);
    let base = v2.run_page(seed);
    let got = sparse.run(page, seed);
    assert_eq!(base.err(), got.err());
    assert_eq!(sparse.waiting, v2.undecided_bits);
    assert_eq!(sparse.accepted, v2.accepted_bits);
    let (pairs, rounds) = got?;
    assert_eq!(rounds, v2.mis_rounds_used);
    compare_output(v2, sparse);
    Ok((pairs, rounds))
}

fn compare_output(v2: &P9V2Buffers, sparse: &Scatter) {
    assert_eq!(sparse.waiting, v2.undecided_bits);
    assert_eq!(sparse.accepted, v2.accepted_bits);
    assert_eq!(sparse.output.tree_sort_buf, v2.output.tree_sort_buf);
    assert_eq!(sparse.output.clusters, v2.output.clusters);
    assert_eq!(sparse.output.non_trees, v2.output.non_trees);
}

// A mask-only edit cannot change the Philox draw. Build once including
// currently blocked candidates. Reopen exactly the lower-priority descendants
// of all inserted and removed vertices. A stable excluded vertex cuts that
// propagation. Every vertex outside the closure sees the same inputs, and all
// edges strictly descend, so solving inside gives the same fixed point as a
// fresh graph. Changing the key, page, radii or class rules requires a rebuild.
struct Session {
    graph: Scatter,
    key: [u32; 2],
    origin: [i32; 2],
    live: Bits,
    dirty: Bits,
}

fn sample(key: [u32; 2], gx: i32, gy: i32) -> HashGridCell8 {
    p9_synth_cell_candidate([BiomeMask2::default(); 4], gx, gy, key)
}

impl Session {
    fn new(page: [i32; 2], seed: u64) -> Self {
        Self {
            graph: Scatter::new(),
            key: [seed as u32, (seed >> 32) as u32],
            origin: page.map(|p| p * P9_PAGE as i32 - P9_HALO as i32),
            live: [0; WIDTH],
            dirty: [0; WIDTH],
        }
    }

    fn bytes(&self) -> usize {
        size_of::<Self>() - size_of::<Scatter>() + self.graph.bytes()
    }

    // An error from either operation invalidates the candidate output. Only
    // a successful solve and pack may replace the last published generation.
    fn start(&mut self, live: &Bits) -> Result<(), P9Error> {
        let key = self.key;
        self.graph.build(self.origin, |gx, gy| sample(key, gx, gy));
        self.live = *live;
        self.graph.waiting = *live;
        self.graph.solve()?;
        self.graph.pack(self.origin, self.key)
    }

    fn edit(&mut self, live: &Bits) -> Result<(), P9Error> {
        for y in 0..WIDTH {
            self.dirty[y] = self.live[y] ^ live[y];
        }
        loop {
            let mut changed = false;
            for y in 0..WIDTH {
                let add = self.graph.pull(y, &self.dirty, &self.dirty).0 & live[y];
                self.graph.next[y] = self.dirty[y] | add;
                changed |= self.graph.next[y] != self.dirty[y];
            }
            if !changed {
                break;
            }
            self.dirty = self.graph.next;
        }
        self.live = *live;
        for y in 0..WIDTH {
            let d = self.dirty[y];
            self.graph.accepted[y] &= !d;
            self.graph.waiting[y] = (self.graph.waiting[y] & !d) | (live[y] & d);
        }
        self.graph.solve()?;
        self.graph.pack(self.origin, self.key)
    }
}

// The same prefiltered masks enter the timed fresh and local runs. For the
// independent grid check, also inject wet samples into the old raw mask path.
fn load_mask(base: &mut P9V2Buffers, water: &[u64; P9_PAGE]) -> Bits {
    base.load_page([0, 0]);
    let mut allowed = [0; WIDTH];
    for (y, bits) in allowed.iter_mut().enumerate() {
        for x in 0..WIDTH {
            let m = 2 * y * P9_MASK_DIM + 2 * x;
            if (P9_HALO..P9_HALO + P9_PAGE).contains(&y)
                && (P9_HALO..P9_HALO + P9_PAGE).contains(&x)
                && water[y - P9_HALO] & (1 << (x - P9_HALO)) != 0
            {
                base.mask_v2[m].flags_tomb |= P9_FLAG_WATER;
            }
            if [m, m + 1, m + P9_MASK_DIM, m + P9_MASK_DIM + 1]
                .iter()
                .all(|&i| base.mask_v2[i].flags_tomb & P9_FLAG_BLOCKED_MASK == 0)
            {
                *bits |= 1 << x;
            }
        }
    }
    allowed
}

fn changed(a: &Bits, b: &Bits) -> u32 {
    a.iter().zip(b).map(|(l, r)| (l ^ r).count_ones()).sum()
}

fn edit_score(base: &mut P9V2Buffers, fresh: &mut Scatter, seed: u64) -> String {
    let mut s = Session::new([0, 0], seed);
    let mut before = [0; WIDTH];
    let mut touched = 0;
    let mut moved = 0;
    let mut distant = 0;
    let mut h = Fnv1a64::new();
    let mut masks = [[0; WIDTH]; 3];
    let bank = hydrology::bank_masks();
    for step in 0..=32 {
        let state = if step == 0 { 0 } else { 2 - step % 2 };
        let mask = load_mask(base, &bank[state]);
        base.run_page(seed).unwrap();
        fresh.from_mask(s.origin, s.key, &mask).unwrap();
        compare_output(base, fresh);
        if step == 0 {
            s.start(&mask).unwrap();
        } else {
            s.edit(&mask).unwrap();
        }
        compare_output(base, &s.graph);
        h.write_u64(s.graph.output.digest());
        if step == 1 {
            touched = s.dirty.iter().map(|v| v.count_ones()).sum::<u32>();
            moved = changed(&s.graph.accepted, &before);
            for y in 0..WIDTH {
                distant += ((s.graph.accepted[y] ^ before[y]) & !(mask[y] ^ masks[0][y])).count_ones();
            }
        }
        masks[state] = mask;
        before = s.graph.accepted;
    }
    assert_eq!(masks[0], masks[2]);
    assert!(distant > 0 && moved > distant && s.bytes() <= 95_904);
    let origin = s.origin;
    let key = s.key;
    let trace = || std::iter::once(&masks[0]).chain(masks[1..].iter().cycle().take(32));
    let (full, local, a, b) = measure_pair_us(
        1,
        2,
        || {
            let mut sig = 0u64;
            for mask in trace() {
                fresh.from_mask(origin, key, mask).unwrap();
                sig = sig.rotate_left(7) ^ read(&fresh.output);
            }
            sig
        },
        || {
            let mut sig = 0u64;
            for (step, mask) in trace().enumerate() {
                if step == 0 {
                    s.start(mask).unwrap();
                } else {
                    s.edit(mask).unwrap();
                }
                sig = sig.rotate_left(7) ^ read(&s.graph.output);
            }
            sig
        },
    );
    assert_eq!(a, b);
    format!(
        concat!(
            r#"{{"edits":32,"includes_initial":true,"session_bytes":{},"changed_mask_cells":{},"#,
            r#""dirty_cells":{},"changed_accepts":{},"outside_mask":{},"digest":"0x{:016x}","#,
            r#""fresh_graph_trace_us":{:.3},"local_trace_us":{:.3}}}"#
        ),
        s.bytes(),
        changed(&masks[0], &masks[1]),
        touched,
        moved,
        distant,
        h.finish(),
        full,
        local
    )
}

fn read(o: &P9Outputs) -> u64 {
    std::hint::black_box(o);
    o.clusters.len() as u64 ^ ((o.non_trees.len() as u64) << 16)
}

/// Both timers include all 36,864 mask samples, closure and packing, with
/// preallocated output capacity. Historical P9 vs darts remains separate.
pub fn benchmark() {
    let mut base = P9V2Buffers::new();
    let mut graph = Scatter::new();
    let seed = 0x5A99_0009_3009_0009;
    let page = [0, 0];
    let (pairs, rounds) = compare(&mut base, &mut graph, page, seed).unwrap();
    let (full, compact, a, b) = measure_pair_us(
        2,
        7,
        || {
            base.load_page(page);
            base.run_page(seed).unwrap();
            read(&base.output)
        },
        || {
            graph.run(page, seed).unwrap();
            read(&graph.output)
        },
    );
    assert_eq!(a, b);
    assert!(graph.bytes() <= 95_904);
    let base_bytes = base.bytes() as usize + size_of::<P9V2Buffers>()
        - size_of_val(&base.origin)
        - 4 * size_of_val(&base.undecided_bits);
    let accepted = graph.output.decoded_points().len();
    let digest = graph.output.digest();
    let edits = edit_score(&mut base, &mut graph, seed);
    println!(
        concat!(
            r#"{{"schema_version":1,"baseline":"P9 synchronous grid","full_bytes":{},"graph_bytes":{},"#,
            r#""pairs":{},"rounds":{},"accepted":{},"digest":"0x{:016x}","full_us":{:.3},"graph_us":{:.3},"bank":{}}}"#
        ),
        base_bytes,
        graph.bytes(),
        pairs,
        rounds,
        accepted,
        digest,
        full,
        compact,
        edits
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEED: u64 = 0x5A99_0009_3009_0009;

    #[test]
    fn signed_pages_match_all_masks_rounds_and_packed_words() {
        let mut grid = P9V2Buffers::new();
        let mut graph = Scatter::new();
        for seed in [SEED, 0, u64::MAX] {
            for z in -2..=2 {
                for x in -2..=2 {
                    compare(&mut grid, &mut graph, [x, z], seed).unwrap();
                    assert!(grid.trees_decode_exactly());
                }
            }
        }
        assert_eq!(compare(&mut grid, &mut graph, [0, 0], SEED), Ok((62_951, 7)));
        assert_eq!(graph.output.digest(), 0x61fbc8041c485344);
        assert_eq!(
            (graph.bytes(), Session::new([0, 0], SEED).bytes()),
            (74_288, 77_376)
        );
    }

    #[test]
    fn long_priority_chain_and_unknown_halo_do_not_drop_an_object() {
        let mut graph = Scatter::new();
        let row = P9_HALO + 4;
        let line = |x: i32, y: i32| {
            if y as usize == row && x < WIDTH as i32 - 2 {
                HashGridCell8 {
                    off_x_q8: 512,
                    off_y_q8: 512,
                    class_state: P9_CLASS_TREE | (P9_STATE_UNDECIDED << 4),
                    yaw_u8: 0,
                    prio_lo: u16::MAX - x as u16,
                }
            } else {
                HashGridCell8::default()
            }
        };
        graph.build([0, 0], line);
        assert_eq!(graph.solve(), Err(P9Error::HaloTooSmall { undecided: 64 }));
        graph.build([0, 0], |x, y| {
            if x < 2 {
                HashGridCell8::default()
            } else {
                line(x, y)
            }
        });
        assert_eq!(graph.solve(), Ok(WIDTH - 4));
        for x in 2..WIDTH - 2 {
            assert_eq!((graph.accepted[row] >> x) & 1, u128::from(x % 2 == 0));
        }

        // Supply the same synthetic chain as a dormant graph. Activating its
        // unknown end refuses the whole page. Removing it must clear all
        // stale waiting bits, even ones reaching the far side of the page.
        let mut s = Session::new([0, 0], SEED);
        s.graph.build([0, 0], line);
        let line_mask = s.graph.waiting;
        s.graph.waiting.fill(0);
        assert_eq!(s.edit(&line_mask), Err(P9Error::HaloTooSmall { undecided: 64 }));
        s.edit(&[0; WIDTH]).unwrap();
        assert_eq!(s.graph.waiting, [0; WIDTH]);
        assert_eq!(s.graph.accepted, [0; WIDTH]);

        // Force an overfull pack and prove a subsequent valid page replaces
        // every partial result without growing any of the output buffers.
        let bytes = s.bytes();
        s.graph.accepted.fill(PAGE_BITS);
        assert_eq!(s.graph.pack(s.origin, s.key), Err(P9Error::OutputFull));
        s.start(&[0; WIDTH]).unwrap();
        assert!(s.graph.output.decoded_points().is_empty());
        assert_eq!(s.bytes(), bytes);
    }

    #[test]
    fn random_mask_edits_and_full_replacements_match_fresh_grid_after_each_cut() {
        let mut s = Session::new([0, 0], SEED);
        let mut grid = P9V2Buffers::new();
        let mut live = load_mask(&mut grid, &[0; P9_PAGE]);
        let mut rng = crate::SplitMix64::new(0x5a990099);
        s.start(&live).unwrap();
        let original = s.graph.output.digest();
        for step in 0..128 {
            if step % 32 == 0 {
                live.fill(0);
            } else if step % 32 == 1 {
                live = load_mask(&mut grid, &[0; P9_PAGE]);
            } else {
                for _ in 0..=step {
                    let x = rng.next_u32() as usize % WIDTH;
                    let z = rng.next_u32() as usize % WIDTH;
                    live[z] ^= 1 << x;
                }
            }
            for (z, row) in live.iter().enumerate() {
                for x in 0..WIDTH {
                    let m = 2 * z * P9_MASK_DIM + 2 * x;
                    for i in [m, m + 1, m + P9_MASK_DIM, m + P9_MASK_DIM + 1] {
                        grid.mask_v2[i].flags_tomb = if row & (1 << x) == 0 { P9_FLAG_BI9_TOMB } else { 0 };
                    }
                }
            }
            let want = grid.run_page(SEED);
            let got = s.edit(&live);
            assert_eq!(want.err(), got.err());
            assert_eq!(grid.undecided_bits, s.graph.waiting);
            assert_eq!(grid.accepted_bits, s.graph.accepted);
            if got.is_ok() {
                compare_output(&grid, &s.graph);
            }
        }
        s.edit(&load_mask(&mut grid, &[0; P9_PAGE])).unwrap();
        assert_eq!(s.graph.output.digest(), original);
    }

    #[test]
    fn flood_bank_changes_competitors_on_unchanged_ground_and_restores_exactly() {
        let mut grid = P9V2Buffers::new();
        let mut session = Session::new([0, 0], SEED);
        let [low, high, restored] = hydrology::bank_masks();
        assert_eq!(low, restored);
        let dry = load_mask(&mut grid, &low);
        session.start(&dry).unwrap();
        let before = session.graph.accepted;
        let digest = session.graph.output.digest();
        let wet = load_mask(&mut grid, &high);
        session.edit(&wet).unwrap();
        grid.run_page(SEED).unwrap();
        compare_output(&grid, &session.graph);
        assert_eq!(changed(&dry, &wet), 109);
        let mut outside = 0;
        for y in 0..WIDTH {
            let flipped = before[y] ^ session.graph.accepted[y];
            assert_eq!(flipped & !session.dirty[y], 0);
            outside += (flipped & !(dry[y] ^ wet[y])).count_ones();
        }
        assert_eq!(outside, 11);
        session.edit(&dry).unwrap();
        assert_eq!(session.graph.output.digest(), digest);
    }
}
