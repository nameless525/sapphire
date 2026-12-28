//! P9 generated classes only. A bounded, disposable cold worker. No mask,
//! graph, priority order or previous accept is retained between calls.
//!
//! A cell cannot be rejected by a lower-priority accept. It would have
//! blocked that accept while undecided. Thus its final result depends only
//! on higher conflicting cells, in this order: any winner rejects it,
//! otherwise any unresolved parent or an unknown exterior makes it wait,
//! otherwise it wins. This is acyclic, including exact priority ties broken
//! by the global cell. It determines the same decisions as synchronous P9.

use super::*;

// This border affects cost only. Unsettled page cells always retry at
// P9_HALO. The entire short window must lie inside the full known region.
const BORDER: usize = 5;
const SIDE: usize = P9_PAGE + 2 * BORDER;
const CELLS: usize = SIDE * SIDE;
// Bound retry churn to one extra pop per eight slots on average.
// Only the timing depends on this threshold or the half-page probe.
const DEFER_LIMIT: u64 = (CELLS / 8) as u64;
const _: () = assert!(CELLS >= 2 * Cook::KEEP * P9_PAD && P9_HALO >= 5 && P9_PAD == 96);
const NIL: u16 = 8191;
const WAIT: u32 = 1 << 31;
const LINK: u32 = 31 << 20;
const OPEN: u32 = 1 << 25;
const WIN: u32 = 2 << 25;
const ACCEPT: u16 = u16::MAX;
const REJECT: u16 = u16::MAX - 1;
const UNKNOWN: u16 = u16::MAX - 2;
const _: () = assert!(P9_PAD_CELLS < UNKNOWN as usize && P9_PAD_CELLS % 2 == 0);
const _: () = assert!(P9_PAGE == 64 && P9_CELL_Q8 == 1024 && BORDER + 2 <= P9_HALO);
const _: () = assert!(CELLS < NIL as usize && 2 * CELLS >= P9_PAD_CELLS);
const _: () =
    assert!(CELLS >= P9_PAGE_CELLS + P9_PAGE_CELLS / 8 && 2 * P9_TREES_CAP <= P9_PAGE_CELLS);
const _: () = assert!(
    P9_SOLVER_RADIUS_Q8[1] <= P9_SOLVER_RADIUS_Q8[2]
        && P9_SOLVER_RADIUS_Q8[2] <= P9_SOLVER_RADIUS_Q8[3]
        && P9_SOLVER_RADIUS_Q8[3] <= 2048
);

// Shared sampling interface for procedural cells and independent hostile
// test fixtures. Enabled cells have class 1..=3, each offset in 0..1024.
// The same coordinates must reproduce the identical sample on every call.
trait Source {
    fn blocked(&self, x: i32, y: i32) -> bool;
    fn sample(&self, x: i32, y: i32) -> HashGridCell8;
}

struct Generated([u32; 2]);

impl Source for Generated {
    #[inline(always)]
    fn blocked(&self, x: i32, y: i32) -> bool {
        let (mx, my) = (2 * x, 2 * y);
        let flags = p9_mask_at(mx, my).flags_tomb
            | p9_mask_at(mx + 1, my).flags_tomb
            | p9_mask_at(mx, my + 1).flags_tomb
            | p9_mask_at(mx + 1, my + 1).flags_tomb;
        flags & P9_FLAG_BLOCKED_MASK != 0
    }

    fn sample(&self, x: i32, y: i32) -> HashGridCell8 {
        // The actual four taps were checked before admitting this cell.
        p9_synth_cell_candidate([BiomeMask2::default(); 4], x, y, self.0)
    }
}

#[derive(Default, Debug, Copy, Clone, PartialEq, Eq)]
struct Cost {
    eligible: u64,
    popped: u64,
    grid_slots: u64,
    pairs: u64,
    ties: u64,
    writes: u64,
    deferred: u64,
    retry_roots: u64,
    retry_visits: u64,
    proof_cells: u64,
    no_winner: bool,
    cut_closed: bool,
    cut_cells: u16,
    cut_slots: u16,
    retry_reads: u64,
    retry_draws: u64,
    packed: u64,
    trees: u64,
}

impl Cost {
    fn mask_samples(self) -> u64 {
        4 * (CELLS as u64 + self.retry_reads)
    }

    fn draws(self) -> u64 {
        self.eligible + 2 * self.ties + self.retry_draws + self.packed
    }
}

struct Cook {
    // One u32 and one byte per short-window cell, reused for the full
    // dependency walk, then reused again for Morton traversal.
    slots: Vec<u32>,
    links: Vec<u8>,
    heads: [u16; 48],
    row: [bool; SIDE],
    cost: Cost,
    output: P9Outputs,
}

impl Cook {
    fn new() -> Self {
        Self {
            slots: vec![0; CELLS],
            links: vec![0; CELLS],
            heads: [NIL; 48],
            row: [false; SIDE],
            cost: Cost::default(),
            output: P9Outputs {
                clusters: Vec::with_capacity(P9_CLUSTERS_CAP),
                non_trees: Vec::with_capacity(P9_NON_TREES_CAP),
                tree_sort_buf: Vec::new(),
            },
        }
    }

    fn bytes(&self) -> usize {
        size_of::<Self>() + self.slots.capacity() * 4 + self.links.capacity() + self.output.bytes()
    }

    // Live bits from low to high: x:10, y:10, next_hi:5, prio_hi:4,
    // class:2, waiting:1. The low 8 link bits live in links. A dead cell
    // has class zero, with its link preserved until its eventual pop.
    fn init(&mut self, origin: [i32; 2], src: &impl Source) {
        self.heads.fill(NIL);
        self.cost = Cost::default();
        for y in 0..SIDE {
            let gy = origin[1] + y as i32;
            for (x, v) in self.row.iter_mut().enumerate() {
                *v = src.blocked(origin[0] + x as i32, gy);
            }
            for x in 0..SIDE {
                let i = y * SIDE + x;
                if self.row[x] {
                    self.slots[i] = 0;
                    continue;
                }
                self.cost.eligible += 1;
                let c = src.sample(origin[0] + x as i32, gy);
                let rank = (u32::from(p9_cell_class(c)) << 4) | u32::from(c.prio_lo >> 12);
                let head = &mut self.heads[rank as usize - 16];
                // Point p is r or more from every exterior offset exactly
                // when p - (-1) >= r and SIDE*1024 - p >= r on both axes.
                // This is a conservative exterior assumption even for shrubs.
                let r = P9_SOLVER_RADIUS_Q8[P9_CLASS_TREE as usize] as usize;
                let inner = r - 1..=SIDE * 1024 - r;
                let rim = !inner.contains(&(x * 1024 + usize::from(c.off_x_q8)))
                    || !inner.contains(&(y * 1024 + usize::from(c.off_y_q8)));
                self.slots[i] = u32::from(c.off_x_q8)
                    | (u32::from(c.off_y_q8) << 10)
                    | (u32::from(*head >> 8) << 20)
                    | (rank << 25)
                    | (u32::from(rim) << 31);
                self.links[i] = *head as u8;
                *head = i as u16;
            }
        }
    }

    fn priority(i: usize, origin: [i32; 2], src: &impl Source) -> u64 {
        let x = origin[0] + (i % SIDE) as i32;
        let y = origin[1] + (i / SIDE) as i32;
        p9_cell_prio(src.sample(x, y), x, y)
    }

    // Never commit a winner or propagate an unknown if a higher contender
    // is still live. Other buckets need no priority comparison. Within the
    // same bucket replay exact priorities only for geometric conflicts.
    fn sweep(&mut self, origin: [i32; 2], src: &impl Source) {
        for &head in self.heads.iter().rev() {
            let mut start = head;
            while start != NIL {
                let mut retry = NIL;
                'cell: while start != NIL {
                    self.cost.popped += 1;
                    let i = start as usize;
                    let c = self.slots[i];
                    start = u16::from(self.links[i]) | (((c & LINK) >> 12) as u16);
                    let class = (c >> 29) & 3;
                    if class == 0 {
                        continue;
                    }
                    let r = P9_SOLVER_RADIUS_Q8[class as usize] as i32;
                    let (ox, oy) = ((c & 1023) as i32, ((c >> 10) & 1023) as i32);
                    let (x, y) = (i % SIDE, i / SIDE);
                    // Every live competitor has radius <= r. Its offset in
                    // each axis is in 0..=1023. Intersect with (p-r,p+r),
                    // open on both sides, before testing the squared norm.
                    let x0 = x.saturating_sub(((r + 1022 - ox) >> 10) as usize);
                    let x1 = (x + (((r - 1 + ox) >> 10) as usize)).min(SIDE - 1);
                    let y0 = y.saturating_sub(((r + 1022 - oy) >> 10) as usize);
                    let y1 = (y + (((r - 1 + oy) >> 10) as usize)).min(SIDE - 1);
                    let mut hits = 0u32;
                    for ny in y0..=y1 {
                        for nx in x0..=x1 {
                            let j = ny * SIDE + nx;
                            self.cost.grid_slots += 1;
                            let n = self.slots[j];
                            if (n >> 29) & 3 == 0 || i == j {
                                continue;
                            }
                            self.cost.pairs += 1;
                            let dx = (nx as i32 - x as i32) * 1024 + (n & 1023) as i32 - ox;
                            let dy = (ny as i32 - y as i32) * 1024 + ((n >> 10) & 1023) as i32 - oy;
                            if dx * dx + dy * dy >= r * r {
                                continue;
                            }
                            if ((n ^ c) >> 25) & 63 == 0 {
                                self.cost.ties += 1;
                                if Self::priority(j, origin, src) > Self::priority(i, origin, src) {
                                    self.cost.deferred += 1;
                                    // Bound adversarial chains in a single bucket.
                                    // Any remaining live page cell takes the
                                    // exact full-halo dependency path below.
                                    if self.cost.deferred >= DEFER_LIMIT {
                                        return;
                                    }
                                    self.slots[i] = (c & !LINK) | (u32::from(retry >> 8) << 20);
                                    self.links[i] = retry as u8;
                                    retry = i as u16;
                                    continue 'cell;
                                }
                            }
                            hits |= 1 << ((ny + 2 - y) * 5 + nx + 2 - x);
                        }
                    }
                    while hits != 0 {
                        self.cost.writes += 1;
                        let d = hits.trailing_zeros() as usize;
                        hits &= hits - 1;
                        let j = i + (d / 5) * SIDE + d % 5 - 2 * SIDE - 2;
                        if c & WAIT != 0 {
                            self.slots[j] |= WAIT;
                        } else {
                            self.slots[j] &= LINK;
                        }
                    }
                    self.slots[i] = if c & WAIT != 0 { OPEN } else { WIN };
                }
                start = retry;
            }
        }
    }

    // Full window fallback. Two 16-bit memo entries per word. A live entry
    // holds its parent's index plus 1, with zero reserved for a root or
    // unseen vertex. Priorities increase strictly on descent. Each descent
    // discovers a vertex and each return finalizes one. No recursion.
    fn memo(&self, i: usize) -> u16 {
        (self.slots[i / 2] >> ((i & 1) * 16)) as u16
    }

    fn record(&mut self, i: usize, v: u16) {
        let shift = (i & 1) * 16;
        let slot = &mut self.slots[i / 2];
        *slot = (*slot & !(65535 << shift)) | (u32::from(v) << shift);
    }

    fn settle(&mut self, root: usize, origin: [i32; 2], src: &impl Source) -> u16 {
        if self.memo(root) >= UNKNOWN {
            return self.memo(root);
        }
        let mut i = root;
        'visit: loop {
            self.cost.retry_visits += 1;
            let (x, y) = (i % P9_PAD, i / P9_PAD);
            let (gx, gy) = (origin[0] + x as i32, origin[1] + y as i32);
            // Roots and every descended cell have already passed the mask.
            self.cost.retry_draws += 1;
            let c = src.sample(gx, gy);
            let mut decision = if (2..P9_PAD - 2).contains(&x) && (2..P9_PAD - 2).contains(&y) {
                ACCEPT
            } else {
                UNKNOWN
            };
            'scan: for ny in y.saturating_sub(2)..=(y + 2).min(P9_PAD - 1) {
                for nx in x.saturating_sub(2)..=(x + 2).min(P9_PAD - 1) {
                    let j = ny * P9_PAD + nx;
                    self.cost.grid_slots += 1;
                    let prior = self.memo(j);
                    // Every ancestor is lower. A second unknown cannot
                    // change an unknown decision, but a winner still can.
                    if i == j
                        || prior == REJECT
                        || (1..UNKNOWN).contains(&prior)
                        || (decision == UNKNOWN && prior == UNKNOWN)
                    {
                        continue;
                    }
                    let (ax, ay) = (origin[0] + nx as i32, origin[1] + ny as i32);
                    self.cost.retry_reads += 1;
                    if src.blocked(ax, ay) {
                        continue;
                    }
                    self.cost.retry_draws += 1;
                    let n = src.sample(ax, ay);
                    self.cost.pairs += 1;
                    if p9_cell_prio(n, ax, ay) <= p9_cell_prio(c, gx, gy)
                        || !p9_conflicts(c, n, [ax - gx, ay - gy])
                    {
                        continue;
                    }
                    match prior {
                        ACCEPT => {
                            decision = REJECT;
                            break 'scan;
                        }
                        UNKNOWN => decision = UNKNOWN,
                        0 => {
                            self.record(j, i as u16 + 1);
                            i = j;
                            continue 'visit;
                        }
                        _ => unreachable!("strictly higher priority cannot be on the parent path"),
                    }
                }
            }
            let parent = self.memo(i);
            self.record(i, decision);
            if parent == 0 {
                return decision;
            }
            i = usize::from(parent) - 1;
        }
    }

    // Preserve all six needed rows at the bottom page edge even if the
    // first winner appears at the very end. A 20-row ring in the same
    // slots changes neither sampling nor the five-row conflict stencil.
    const KEEP: usize = P9_HALO + 4;
    const LAST: usize = P9_HALO + P9_PAGE - 1;
    // Rows 2..=LAST, with 92 known centres in each row.
    const PREFIX: u64 = ((Self::LAST - 1) * (P9_PAD - 4)) as u64;
    const PREVIOUS: usize = 11;
    const DIRECTIONS: [usize; 24] = [
        Self::PREVIOUS,
        7,
        13,
        17,
        6,
        8,
        16,
        18,
        0,
        1,
        2,
        3,
        4,
        5,
        9,
        10,
        14,
        15,
        19,
        20,
        21,
        22,
        23,
        24,
    ];

    #[inline(always)]
    fn higher(priority: u32, other: u32, x: i32, y: i32, d: usize) -> bool {
        let dx = (d % 5) as i32 - 2;
        let dy = (d / 5) as i32 - 2;
        other > priority
            || (other == priority && ((y + dy) as u16, (x + dx) as u16) > (y as u16, x as u16))
    }

    // The higher key always has the greater or equal radius.
    #[inline(always)]
    fn overlap(c: u32, n: u32, higher: u32, d: usize) -> bool {
        let dx = (d % 5) as i32 - 2;
        let dy = (d / 5) as i32 - 2;
        let r = P9_SOLVER_RADIUS_Q8[(higher >> 24) as usize] as i32;
        let ax = dx * 1024 + (n & 1023) as i32 - (c & 1023) as i32;
        let ay = dy * 1024 + (n >> 10) as i32 - (c >> 10) as i32;
        ax * ax + ay * ay < r * r
    }

    // A full page can legitimately have no first winner. If all eligible
    // known cells have a higher conflicting neighbour, every round is the
    // initial round. One witness per cell suffices. The true rim waits.
    fn no_winner(&mut self, origin: [i32; 2], src: &impl Source) -> bool {
        let (rows, _) = self.slots.as_chunks_mut::<2>();
        for y in 0..P9_PAD {
            let gy = origin[1] + y as i32;
            let base = (y % Self::KEEP) * P9_PAD;
            for (x, entry) in rows[base..base + P9_PAD].iter_mut().enumerate() {
                let gx = origin[0] + x as i32;
                self.cost.retry_reads += 1;
                if src.blocked(gx, gy) {
                    *entry = [0, 0];
                    continue;
                }
                let c = src.sample(gx, gy);
                self.cost.retry_draws += 1;
                *entry = [
                    u32::from(c.off_x_q8) | (u32::from(c.off_y_q8) << 10),
                    (p9_cell_prio(c, gx, gy) >> 32) as u32,
                ];
            }
            if y < 4 {
                continue;
            }
            let cy = y - 2;
            let y0 = gy - 2;
            'cell: for x in 2..P9_PAD - 2 {
                self.cost.proof_cells += 1;
                let i = cy % Self::KEEP * P9_PAD + x;
                let [c, priority] = rows[i];
                if priority == 0 {
                    continue;
                }
                let x0 = origin[0] + x as i32;
                // The preceding centre is in the same contiguous row.
                self.cost.grid_slots += 1;
                let [n, other] = rows[i - 1];
                if other != 0 {
                    self.cost.pairs += 1;
                    if Self::higher(priority, other, x0, y0, Self::PREVIOUS)
                        && Self::overlap(c, n, other, Self::PREVIOUS)
                    {
                        continue 'cell;
                    }
                }
                for &d in &Self::DIRECTIONS[1..] {
                    self.cost.grid_slots += 1;
                    let [n, other] = rows[((cy + d / 5 - 2) % Self::KEEP) * P9_PAD + x + d % 5 - 2];
                    if other == 0 {
                        continue;
                    }
                    self.cost.pairs += 1;
                    if Self::higher(priority, other, x0, y0, d) && Self::overlap(c, n, other, d) {
                        continue 'cell;
                    }
                }
                return false;
            }
        }
        true
    }

    // Let S contain every eligible point through the page's last row,
    // including the true rim there. A winner in S rules out this proof.
    // Otherwise, all known points at least two rows above the cut already
    // have a higher blocker in S. Recheck the last two rows of S using
    // only blockers in S. Any known outsider touching S must likewise
    // have a higher blocker there. No winner can then be the first to
    // settle any member of S. Changes at row 82 or beyond are harmless.
    //
    // At the first failure after the page, sampling has reached row 82
    // or later. Even after row 95 the ring contains every row 76..81.
    fn closed_prefix(&mut self, origin: [i32; 2]) -> bool {
        let (rows, _) = self.slots.as_chunks::<2>();
        for y in Self::LAST - 1..=Self::LAST + 2 {
            let gy = origin[1] + y as i32;
            'cell: for x in 2..P9_PAD - 2 {
                self.cost.cut_cells += 1;
                let [c, priority] = rows[y % Self::KEEP * P9_PAD + x];
                if priority == 0 {
                    continue;
                }
                let gx = origin[0] + x as i32;
                let mut touches = y <= Self::LAST;
                for d in Self::DIRECTIONS {
                    let ny = y + d / 5 - 2;
                    if ny > Self::LAST {
                        continue;
                    }
                    self.cost.grid_slots += 1;
                    self.cost.cut_slots += 1;
                    let [n, other] = rows[ny % Self::KEEP * P9_PAD + x + d % 5 - 2];
                    if other == 0 {
                        continue;
                    }
                    self.cost.pairs += 1;
                    if Self::higher(priority, other, gx, gy, d) {
                        if Self::overlap(c, n, other, d) {
                            continue 'cell;
                        }
                    } else if !touches && Self::overlap(c, n, priority, d) {
                        touches = true;
                    }
                }
                if touches {
                    return false;
                }
            }
        }
        true
    }

    fn solve(&mut self, page: [i32; 2], src: &impl Source) -> Result<(), P9Error> {
        self.solve_with::<true>(page, src)
    }

    // Keep the original full replay as a separately measured control.
    fn solve_with<const CUT: bool>(
        &mut self,
        page: [i32; 2],
        src: &impl Source,
    ) -> Result<(), P9Error> {
        let corner = page.map(|p| p * P9_PAGE as i32);
        let origin = corner.map(|p| p - BORDER as i32);
        self.init(origin, src);
        self.sweep(origin, src);
        // Every definite short-window result remains definite in the full
        // window. Re-evaluate all other page cells from the true 16-cell
        // boundary. Reuse dead links as the 64x64 page decision image.
        for y in 0..P9_PAGE {
            let row = (y + BORDER) * SIDE + BORDER;
            for x in 0..P9_PAGE {
                let state = (self.slots[row + x] >> 25) as u8;
                self.links[y * P9_PAGE + x] = state;
                self.cost.retry_roots += u64::from(state != 0 && state != 2);
            }
        }
        if self.cost.retry_roots != 0 {
            let full = corner.map(|p| p - P9_HALO as i32);
            if self.cost.retry_roots >= P9_PAGE_CELLS as u64 / 2 {
                self.cost.no_winner = self.no_winner(full, src);
                if CUT && !self.cost.no_winner && self.cost.proof_cells > Self::PREFIX {
                    self.cost.cut_closed = self.closed_prefix(full);
                }
            }
            if self.cost.no_winner || self.cost.cut_closed {
                // Every eligible page point waits. A definite short-window
                // rejection would require a winner, so every zero is blocked.
                for tag in &mut self.links[..P9_PAGE_CELLS] {
                    *tag = u8::from(*tag != 0);
                }
                return Err(P9Error::HaloTooSmall {
                    undecided: self.cost.retry_roots as u32,
                });
            }
            self.slots[..P9_PAD_CELLS / 2].fill(0);
            let mut undecided = 0;
            for id in 0..P9_PAGE_CELLS {
                let state = self.links[id];
                if state == 0 || state == 2 {
                    continue;
                }
                let root = (id / P9_PAGE + P9_HALO) * P9_PAD + id % P9_PAGE + P9_HALO;
                self.links[id] = match self.settle(root, full, src) {
                    ACCEPT => 2,
                    REJECT => 0,
                    UNKNOWN => {
                        undecided += 1;
                        1
                    }
                    _ => unreachable!("unsettled page root"),
                };
            }
            if undecided != 0 {
                return Err(P9Error::HaloTooSmall { undecided });
            }
        }
        Ok(())
    }

    // The high 12 Morton bits of (x_q8 >> 4, y_q8 >> 4) interleave the
    // 6-bit cell coordinates. There is at most one accepted tree per cell,
    // so lower bits never break a tie. Save precisely the bits needed by
    // the wire encoder (two offsets, tint, yaw and scale) and a presence
    // bit, since an all-zero record is legal. Non-trees keep raster order.
    fn pack(&mut self, page: [i32; 2], src: &impl Source) -> Result<(), P9Error> {
        self.output.clusters.clear();
        self.output.non_trees.clear();
        self.links[P9_PAGE_CELLS..P9_PAGE_CELLS + P9_PAGE_CELLS / 8].fill(0);
        let corner = page.map(|p| p * P9_PAGE as i32);
        for id in 0..P9_PAGE_CELLS {
            if self.links[id] != 2 {
                continue;
            }
            let (x, y) = ((id % P9_PAGE) as u16, (id / P9_PAGE) as u16);
            let c = src.sample(corner[0] + i32::from(x), corner[1] + i32::from(y));
            self.cost.packed += 1;
            if p9_cell_class(c) == P9_CLASS_TREE {
                if self.cost.trees == P9_TREES_CAP as u64 {
                    return Err(P9Error::OutputFull);
                }
                self.cost.trees += 1;
                let m = morton2_encode(x, y) as usize;
                self.slots[m] = u32::from(c.off_x_q8)
                    | (u32::from(c.off_y_q8) << 10)
                    | (u32::from(c.prio_lo & 255) << 20)
                    | (u32::from(c.yaw_u8 >> 6) << 28)
                    | (u32::from(c.prio_lo >> 14) << 30);
                self.links[P9_PAGE_CELLS + m / 8] |= 1 << (m % 8);
            } else {
                if self.output.non_trees.len() == P9_NON_TREES_CAP {
                    return Err(P9Error::OutputFull);
                }
                self.output.non_trees.push(ScatterInstMl8 {
                    x_q8: (x << 10) + c.off_x_q8,
                    y_q8: (y << 10) + c.off_y_q8,
                    class_yaw: (u16::from(p9_cell_class(c)) << 8) | u16::from(c.yaw_u8),
                    scale_var: c.prio_lo,
                });
            }
        }
        let mut count = 0;
        for i in 0..P9_PAGE_CELLS / 8 {
            let mut bits = self.links[P9_PAGE_CELLS + i];
            while bits != 0 {
                let m = 8 * i + bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let (x, y) = crate::morton2_decode(m as u32);
                self.links[2 * count] = x as u8;
                self.links[2 * count + 1] = y as u8;
                // At most m earlier records, so this never clobbers a future read.
                self.slots[count] = self.slots[m];
                count += 1;
            }
        }
        P9Outputs::pack_sorted(&mut self.output.clusters, count, |k| {
            let w = self.slots[k];
            let x = (u16::from(self.links[2 * k]) << 10) + (w & 1023) as u16;
            let y = (u16::from(self.links[2 * k + 1]) << 10) + ((w >> 10) & 1023) as u16;
            let tint_scale = ((w >> 20) & 255) as u16 | (((w >> 30) as u16) << 14);
            let yaw = (((w >> 28) & 3) as u8) << 6;
            ((x, y), yaw, tint_scale)
        })
    }

    // As in P9, only a complete success may publish this worker's output.
    fn run(&mut self, page: [i32; 2], seed: u64) -> Result<(), P9Error> {
        let src = Generated([seed as u32, (seed >> 32) as u32]);
        self.solve(page, &src)?;
        self.pack(page, &src)
    }
}

// Deliberately hostile synthetic priority order. Every cell shares one
// bucket, the unknown western rim reaches the whole page, and the retry
// guard abandons the local sweep. There is no valid output in this case.
struct Wall;

impl Source for Wall {
    fn blocked(&self, _x: i32, _y: i32) -> bool {
        false
    }

    fn sample(&self, x: i32, y: i32) -> HashGridCell8 {
        HashGridCell8 {
            off_x_q8: 512,
            off_y_q8: 512,
            class_state: P9_CLASS_TREE | (P9_STATE_UNDECIDED << 4),
            prio_lo: u16::MAX - (x + 128) as u16,
            yaw_u8: u8::MAX - (y + 128) as u8,
        }
    }
}

// Raising the last known corner above its neighbours falsifies the
// certificate. Its local win leaves the page interior unresolved.
struct Corner;

impl Source for Corner {
    fn blocked(&self, _x: i32, _y: i32) -> bool {
        false
    }
    fn sample(&self, x: i32, y: i32) -> HashGridCell8 {
        let mut c = Wall.sample(x, y);
        if (x, y) == (77, 77) {
            c.prio_lo = u16::MAX;
        }
        c
    }
}

fn direct(grid: &mut P9V2Buffers, page: [i32; 2], src: &impl Source) -> u64 {
    grid.origin = page.map(|p| p * P9_PAGE as i32 - P9_HALO as i32);
    for (i, c) in grid.grid.iter_mut().enumerate() {
        let x = grid.origin[0] + (i % P9_PAD) as i32;
        let y = grid.origin[1] + (i / P9_PAD) as i32;
        *c = if src.blocked(x, y) {
            HashGridCell8::default()
        } else {
            src.sample(x, y)
        };
    }
    P9_PAD_CELLS as u64 + grid.solve_mis_to_closure(p9_solver_radius_q8(P9_CLASS_TREE))
}

fn decisions(grid: &P9V2Buffers, cold: &Cook) {
    for y in 0..P9_PAGE {
        for x in 0..P9_PAGE {
            let bit = 1u128 << (x + P9_HALO);
            let row = y + P9_HALO;
            let state = if grid.accepted_bits[row] & bit != 0 {
                2
            } else if grid.undecided_bits[row] & bit != 0 {
                1
            } else {
                0
            };
            assert_eq!(cold.links[y * P9_PAGE + x], state, "at ({x},{y})");
        }
    }
}

const SEED: u64 = 0x5A99_0009_3009_0009;

fn compare(
    grid: &mut P9V2Buffers,
    cook: &mut Cook,
    page: [i32; 2],
    seed: u64,
) -> Result<u64, P9Error> {
    grid.load_page(page);
    let want = grid.run_page(seed);
    let src = Generated([seed as u32, (seed >> 32) as u32]);
    let got = cook.solve(page, &src);
    decisions(grid, cook);
    let got = got.and_then(|_| cook.pack(page, &src));
    assert_eq!(want.err(), got.err());
    let work = want?;
    assert_eq!(grid.output.non_trees, cook.output.non_trees);
    assert_eq!(grid.output.clusters, cook.output.clusters);
    assert_eq!(cook.cost.trees, grid.output.tree_sort_buf.len() as u64);
    Ok(work)
}

impl Cost {
    // Charge every popped or scanned cell (including dead slots), tie
    // replay, suppression write and retry. The four individual mask taps
    // per terrain read are additional. The cut counts its centres separately
    // and its cached neighbour reads in grid_slots. Its cut_slots subtotal
    // must not be charged twice. Keep synthetic sources separate.
    fn solve_visits(self) -> u64 {
        let retry = if self.retry_roots == 0 {
            0
        } else {
            let clear = if self.no_winner || self.cut_closed {
                0
            } else {
                P9_PAD_CELLS / 2
            };
            (clear + P9_PAGE_CELLS) as u64
                + self.retry_visits
                + self.retry_reads
                + self.proof_cells
                + u64::from(self.cut_cells)
        };
        (48 + CELLS + P9_PAGE_CELLS) as u64
            + self.popped
            + self.grid_slots
            + 2 * self.ties
            + self.writes
            + retry
    }

    fn charges(self, clusters: &[TreeClusterExact40]) -> u64 {
        // Pack scan, clear and read the presence map, replay + emit,
        // compact + group + write each tree. Non-final short groups
        // inspect the next tree once more when its position fails to fit.
        let breaks = clusters
            .iter()
            .rev()
            .skip(1)
            .filter(|c| c.alive_mask != u16::MAX)
            .count();
        let pack = (P9_PAGE_CELLS + 2 * (P9_PAGE_CELLS / 8) + clusters.len() + breaks) as u64
            + 2 * self.packed
            + 3 * self.trees;
        self.solve_visits() + self.mask_samples() + pack
    }
}

fn read(o: &P9Outputs) -> u64 {
    std::hint::black_box(o);
    o.clusters.len() as u64 ^ ((o.non_trees.len() as u64) << 16)
}

fn read_cold(cook: &Cook) -> u64 {
    std::hint::black_box(&cook.cost);
    read(&cook.output)
}

fn requests() -> impl Iterator<Item = ([i32; 2], u64)> {
    [SEED, 0, u64::MAX]
        .into_iter()
        .flat_map(|seed| (-1..=1).flat_map(move |y| (-1..=1).map(move |x| ([x, y], seed))))
}

fn trace(grid: &mut P9V2Buffers, cook: &mut Cook) -> String {
    let mut h = Fnv1a64::new();
    let (mut retry_pages, mut roots, mut visits, mut high, mut charges) = (0, 0, 0, 0, 0);
    for (p, s) in requests() {
        compare(grid, cook, p, s).unwrap();
        let c = cook.cost;
        retry_pages += u64::from(c.retry_roots != 0);
        roots += c.retry_roots;
        visits += c.retry_visits;
        high = high.max(c.retry_visits);
        charges += c.charges(&cook.output.clusters);
        h.write_u64(cook.output.digest());
    }
    let (full, cold, a, b) = measure_pair_us(
        1,
        2,
        || {
            requests().fold(0u64, |sig, (p, s)| {
                grid.load_page(p);
                std::hint::black_box(grid.run_page(s).unwrap());
                sig.rotate_left(7) ^ read(&grid.output)
            })
        },
        || {
            requests().fold(0u64, |sig, (p, s)| {
                cook.run(p, s).unwrap();
                sig.rotate_left(7) ^ read_cold(cook)
            })
        },
    );
    assert_eq!(a, b);
    format!(
        concat!(
            r#"{{"pages":{},"retry_pages":{},"retry_roots":{},"retry_visits":{},"max_visits_per_page":{},"#,
            r#""charged_visits":{},"digest":"0x{:016x}","grid_us":{:.3},"cold_us":{:.3}}}"#
        ),
        requests().count(),
        retry_pages,
        roots,
        visits,
        high,
        charges,
        h.finish(),
        full,
        cold
    )
}

fn wall<const CUT: bool>(
    grid: &mut P9V2Buffers,
    cook: &mut Cook,
    src: &impl Source,
    label: &str,
) -> String {
    let grid_work = direct(grid, [0, 0], src);
    let unknown = grid.undecided_in_page();
    let want = Err(P9Error::HaloTooSmall { undecided: unknown });
    assert_eq!(unknown, P9_PAGE_CELLS as u32);
    assert_eq!(cook.solve_with::<CUT>([0, 0], src), want);
    assert_eq!(cook.cost.deferred, DEFER_LIMIT);
    decisions(grid, cook);
    let c = cook.cost;
    let (full, cold, _, _) = measure_pair_us(
        1,
        2,
        || {
            let n = direct(grid, [0, 0], src);
            std::hint::black_box(&grid.undecided_bits);
            n
        },
        || {
            assert_eq!(cook.solve_with::<CUT>([0, 0], src), want);
            std::hint::black_box(&cook.links);
            cook.cost.pairs
        },
    );
    format!(
        concat!(
            r#"{{"case":"{}","undecided":{},"deferred":{},"retry_roots":{},"retry_visits":{},"#,
            r#""cut_closed":{},"cut_cells":{},"cut_slots":{},"#,
            r#""proof_cells":{},"no_winner":{},"retry_reads":{},"pairs":{},"grid_work":{},"cold_visits":{},"grid_us":{:.3},"cold_us":{:.3}}}"#
        ),
        label,
        unknown,
        c.deferred,
        c.retry_roots,
        c.retry_visits,
        c.cut_closed,
        c.cut_cells,
        c.cut_slots,
        c.proof_cells,
        c.no_winner,
        c.retry_reads,
        c.pairs,
        grid_work,
        c.solve_visits(),
        full,
        cold
    )
}

// All three timers start from the coordinate and seed. Storage is already
// reserved. Even the independent dart control reloads its page mask.
pub fn benchmark() {
    let page = [0, 0];
    let mut grid = P9V2Buffers::new();
    let mut cook = Cook::new();
    let mut darts = P9BaselineBuffers::new(page);
    let bytes = cook.bytes();
    assert!(bytes <= 95_904);
    let grid_bytes = grid.bytes() as usize + size_of::<P9V2Buffers>()
        - size_of_val(&grid.origin)
        - 4 * size_of_val(&grid.undecided_bits);
    let grid_work = compare(&mut grid, &mut cook, page, SEED).unwrap();
    let c = cook.cost;
    let digest = cook.output.digest();
    let charged = c.charges(&cook.output.clusters);
    let clusters = cook.output.clusters.len();
    let (full, cold, a, b) = measure_pair_us(
        2,
        7,
        || {
            grid.load_page(page);
            std::hint::black_box(grid.run_page(SEED).unwrap());
            read(&grid.output)
        },
        || {
            cook.run(page, SEED).unwrap();
            read_cold(&cook)
        },
    );
    assert_eq!(a, b);
    let (dart_us, other_cold, dart_work, _) = measure_pair_us(
        2,
        7,
        || {
            for (y, row) in darts.mask.chunks_exact_mut(2 * P9_PAGE).enumerate() {
                for (x, m) in row.iter_mut().enumerate() {
                    *m = p9_mask_at(x as i32, y as i32);
                }
            }
            let n = darts.run(SEED).unwrap();
            std::hint::black_box(&darts.accepted);
            n
        },
        || {
            cook.run(page, SEED).unwrap();
            read_cold(&cook)
        },
    );
    assert_ne!(darts.accepted.len(), c.packed as usize);
    let batch = trace(&mut grid, &mut cook);
    let adverse = wall::<true>(&mut grid, &mut cook, &Wall, "synthetic single bucket");
    let cut = wall::<true>(&mut grid, &mut cook, &Corner, "synthetic last known corner");
    let late = wall::<false>(&mut grid, &mut cook, &Corner, "synthetic last known corner");
    assert_eq!(bytes, cook.bytes());
    println!(
        concat!(
            r#"{{"schema_version":1,"baseline":"P9 synchronous grid","reuse_page_data":false,"#,
            r#""grid_bytes":{},"worker_bytes":{},"first_border":{},"halo":{},"grid_work":{},"#,
            r#""charged_visits":{},"cells":{},"eligible":{},"mask_samples":{},"draws":{},"#,
            r#""popped":{},"grid_slots":{},"pairs":{},"ties":{},"deferred":{},"writes":{},"#,
            r#""retry_roots":{},"accepted":{},"trees":{},"clusters":{},"digest":"0x{:016x}","#,
            r#""grid_us":{:.3},"cold_us":{:.3},"batch":{},"adverse":{},"late_winner":{},"late_winner_cut":{},"#,
            r#""darts":{{"equivalent_output":false,"accepted":{},"work":{},"worker_bytes":{},"#,
            r#""dart_us":{:.3},"cold_us":{:.3}}}}}"#
        ),
        grid_bytes,
        bytes,
        BORDER,
        P9_HALO,
        grid_work,
        charged,
        CELLS,
        c.eligible,
        c.mask_samples(),
        c.draws(),
        c.popped,
        c.grid_slots,
        c.pairs,
        c.ties,
        c.deferred,
        c.writes,
        c.retry_roots,
        c.packed,
        c.trees,
        clusters,
        digest,
        full,
        cold,
        batch,
        adverse,
        late,
        cut,
        darts.accepted.len(),
        dart_work,
        darts.bytes() + size_of::<P9BaselineBuffers>() as u64,
        dart_us,
        other_cold
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(class: u8, x: u16, y: u16, priority: u16) -> HashGridCell8 {
        HashGridCell8 {
            off_x_q8: x,
            off_y_q8: y,
            class_state: class | (P9_STATE_UNDECIDED << 4),
            yaw_u8: 0,
            prio_lo: priority,
        }
    }

    struct Scene<F>(F);

    impl<F: Fn(i32, i32) -> HashGridCell8> Source for Scene<F> {
        fn blocked(&self, x: i32, y: i32) -> bool {
            (self.0)(x, y).class_state == 0
        }
        fn sample(&self, x: i32, y: i32) -> HashGridCell8 {
            (self.0)(x, y)
        }
    }

    fn check(grid: &mut P9V2Buffers, cook: &mut Cook, src: &impl Source) -> Result<(), P9Error> {
        direct(grid, [0, 0], src);
        let actual = cook.solve([0, 0], src);
        decisions(grid, cook);
        let undecided = grid.undecided_in_page();
        if undecided != 0 {
            assert_eq!(actual, Err(P9Error::HaloTooSmall { undecided }));
            return actual;
        }
        actual.unwrap();
        let want = grid.output.pack_outputs(|i| grid.grid[i]);
        let got = cook.pack([0, 0], src);
        assert_eq!(want.err(), got.err());
        if got.is_ok() {
            assert_eq!(grid.output.clusters, cook.output.clusters);
            assert_eq!(grid.output.non_trees, cook.output.non_trees);
        }
        got
    }

    #[test]
    fn signed_pages_include_all_interiors_and_wire_words() {
        let mut grid = P9V2Buffers::new();
        let mut cook = Cook::new();
        let mut h = Fnv1a64::new();
        let mut retry_pages = 0;
        let mut max_roots = 0;
        for s in [0, SEED, u64::MAX, 0x77aa44dd6645221a] {
            for y in -5..=5 {
                for x in -5..=5 {
                    compare(&mut grid, &mut cook, [x, y], s).unwrap();
                    h.write_u64(cook.output.digest());
                    retry_pages += usize::from(cook.cost.retry_roots != 0);
                    max_roots = max_roots.max(cook.cost.retry_roots);
                }
            }
        }
        for p in [
            [-512, -512],
            [-512, 511],
            [511, -512],
            [511, 511],
            [1024, -1024],
        ] {
            compare(&mut grid, &mut cook, p, u64::MAX).unwrap();
        }
        assert_eq!(h.finish(), 0xd24ad1de22653598);
        assert_eq!((retry_pages, max_roots), (72, 5));
        assert_eq!(cook.bytes(), 48_436);
        assert_eq!(cook.output.tree_sort_buf.capacity(), 0);
    }

    #[test]
    fn adjacent_seams_and_permuted_worker_replays() {
        let pages = [[-1, -1], [0, -1], [1, -1], [-1, 0], [0, 0], [1, 0]];
        let mut grid = P9V2Buffers::new();
        let mut workers: Vec<_> = (0..8).map(|_| Cook::new()).collect();
        let mut expected = [0; 6];
        let mut previous = Vec::new();
        for (i, p) in pages.into_iter().enumerate() {
            compare(&mut grid, &mut workers[0], p, SEED).unwrap();
            let output = &workers[0].output;
            expected[i] = output.digest();
            let points: Vec<_> = output
                .decoded_points()
                .into_iter()
                .map(|(x, y, c)| {
                    (
                        i64::from(x) + i64::from(p[0]) * 65536,
                        i64::from(y) + i64::from(p[1]) * 65536,
                        p9_class_radius_q8(c),
                    )
                })
                .collect();
            for &(x, y, r) in &points {
                for &(a, b, t) in &previous {
                    let d = r.max(t);
                    assert!((x - a) * (x - a) + (y - b) * (y - b) >= d * d);
                }
            }
            previous.extend(points);
        }
        for count in 1..=8 {
            for (i, j) in [5, 2, 4, 1, 0, 3, 1, 4].into_iter().enumerate() {
                let worker = &mut workers[i % count];
                worker.run(pages[j], SEED).unwrap();
                assert_eq!(worker.output.digest(), expected[j]);
            }
        }
    }

    #[test]
    fn equal_random_bits_wrap_coordinates_and_exact_radius_is_open() {
        let mut grid = P9V2Buffers::new();
        let mut cook = Cook::new();
        // Tangent, 1 Q8 unit inside, 1 Q8 unit outside. All three classes,
        // both axes and both signs. Includes two-cell tree conflicts.
        for class in 1..=3 {
            let r = P9_SOLVER_RADIUS_Q8[class as usize] as i32;
            let step = (r + 1023) / 1024;
            for axis in 0..2 {
                for sign in [-1, 1] {
                    for delta in [-1, 0, 1] {
                        let source = Scene(|x: i32, y: i32| {
                            let p = [x - 32, y - 32];
                            let j = p[axis] * sign;
                            if p[1 - axis] != 0 || (j != 0 && j != step) {
                                return HashGridCell8::default();
                            }
                            let mut pos = [512u16; 2];
                            let q = if j == 0 {
                                step * 1024 - r + 1
                            } else {
                                1 + delta
                            };
                            pos[axis] = if sign > 0 { q } else { 960 - q } as u16;
                            candidate(class, pos[0], pos[1], 777)
                        });
                        check(&mut grid, &mut cook, &source).unwrap();
                        assert_eq!(cook.cost.packed, if delta < 0 { 1 } else { 2 });
                    }
                }
            }
        }
        let wrap = Scene(|x: i32, y: i32| {
            if (-1..=1).contains(&x) && y == 10 {
                candidate(3, 512, 512, 777)
            } else {
                HashGridCell8::default()
            }
        });
        check(&mut grid, &mut cook, &wrap).unwrap();
        assert_eq!(cook.cost.packed, 1);
        assert!(grid.accepted_bits[P9_HALO + 10] & (1 << (P9_HALO + 1)) != 0);
    }

    #[test]
    fn crossed_halo_and_full_retry_guard_do_not_truncate_the_chain() {
        let mut grid = P9V2Buffers::new();
        let mut cook = Cook::new();
        for first in [-16, -14] {
            let chain = Scene(|x: i32, y: i32| {
                if x >= first && y == 10 {
                    candidate(3, 512, 512, (1024 - x) as u16)
                } else {
                    HashGridCell8::default()
                }
            });
            let result = check(&mut grid, &mut cook, &chain);
            if first == -16 {
                assert_eq!(result, Err(P9Error::HaloTooSmall { undecided: 64 }));
            } else {
                result.unwrap();
                assert_eq!(cook.cost.packed, 32);
            }
            assert_eq!(cook.cost.retry_roots, 64);
        }
        assert_eq!(
            check(&mut grid, &mut cook, &Wall),
            Err(P9Error::HaloTooSmall { undecided: 4096 })
        );
        assert_eq!(cook.cost.deferred, DEFER_LIMIT);
        assert!(cook.cost.popped <= 2 * CELLS as u64);
        assert!(cook.cost.retry_visits <= 2 * P9_PAD_CELLS as u64);
        assert!(cook.cost.no_winner);
        assert_eq!((cook.cost.proof_cells, cook.cost.retry_visits), (8464, 0));
        // Identical random bits leave the global cell as the tie break.
        // Crossing -1 to 0 puts a true winner inside the known region.
        let ties = Scene(|_, _| candidate(3, 0, 0, 0));
        assert!(cook.no_winner([0, 0], &ties));
        assert!(!cook.no_winner([-16, -16], &ties));
        let tangent = Scene(|_, _| candidate(2, 0, 0, 0));
        assert!(!cook.no_winner([0, 0], &tangent));
        // Exactly half the page is eligible and all of it points toward
        // the true western rim. The empty half must stay empty.
        let stripes = Scene(|x: i32, y: i32| {
            if y & 1 == 0 {
                Wall.sample(x, y)
            } else {
                HashGridCell8::default()
            }
        });
        assert_eq!(
            check(&mut grid, &mut cook, &stripes),
            Err(P9Error::HaloTooSmall { undecided: 2048 })
        );
        assert!(cook.cost.no_winner);
        // The final known cell alone has no higher witness. A full scan
        // has no cut either, so replay must include that corner.
        let last = Scene(|x: i32, y: i32| {
            if x <= 77 && y <= 77 {
                let mut c = candidate(3, 512, 512, (128 + x) as u16);
                c.yaw_u8 = (128 + y) as u8;
                c
            } else {
                HashGridCell8::default()
            }
        });
        check(&mut grid, &mut cook, &last).unwrap();
        assert!(!cook.cost.no_winner);
        assert_eq!(cook.cost.proof_cells, 8464);
        assert!(cook.cost.cut_cells > 0 && !cook.cost.cut_closed);
        assert!(cook.cost.retry_visits > 0);
        // Remove only the true outer rim. Exactly the same local work now
        // resolves every page root, including 182 synchronous rounds.
        let closed = Scene(|x: i32, y: i32| {
            if (-14..78).contains(&x) && (-14..78).contains(&y) {
                Wall.sample(x, y)
            } else {
                HashGridCell8::default()
            }
        });
        check(&mut grid, &mut cook, &closed).unwrap();
        assert_eq!(grid.mis_rounds_used, 182);
        assert_eq!(
            (cook.cost.retry_roots, cook.cost.retry_visits),
            (4096, 9024)
        );
        assert_eq!(cook.output.digest(), 0xd1a6357671690da5);
        compare(&mut grid, &mut cook, [0, 0], SEED).unwrap();
        assert_eq!(cook.output.digest(), 0x61fbc8041c485344);
    }

    #[test]
    fn changing_eligibility_and_repeated_keys_rebuild_from_scratch() {
        let mut grid = P9V2Buffers::new();
        let mut cook = Cook::new();
        let mut masks = [0u128; P9_PAD];
        let mut rng = crate::SplitMix64::new(0x5a99_00c0_1d00);
        for step in 0..48 {
            for row in &mut masks {
                *row = (0..4).fold(0, |r, _| r << 32 | u128::from(rng.next_u32()));
                if step % 3 == 0 {
                    *row |= *row >> 1;
                }
            }
            let key = Generated([u32::MAX, step % 4]);
            let src = Scene(|x: i32, y: i32| {
                if masks[(y + 16) as usize] & (1 << (x + 16)) != 0 {
                    key.sample(x, y)
                } else {
                    HashGridCell8::default()
                }
            });
            check(&mut grid, &mut cook, &src).unwrap();
        }
    }

    #[test]
    fn exact_caps_zero_morton_record_and_recovery_after_overflow() {
        let mut grid = P9V2Buffers::new();
        let mut cook = Cook::new();
        let bytes = cook.bytes();
        // Triangular lattice. Both separations exceed the solver radius,
        // all offsets are multiples of 64 <= 960, and >1,024 trees survive.
        let forest = Scene(|x: i32, y: i32| {
            let v = (-1024 * y).rem_euclid(1472);
            let row = (1024 * y + v) / 1472;
            let u = (832 * (row & 1) - 1024 * x).rem_euclid(1664);
            if u < 1024 && v < 1024 {
                candidate(3, u as u16, v as u16, 0)
            } else {
                HashGridCell8::default()
            }
        });
        assert_eq!(
            check(&mut grid, &mut cook, &forest),
            Err(P9Error::OutputFull)
        );
        assert_eq!(cook.cost.trees, P9_TREES_CAP as u64);
        let shrubs = Scene(|_, _| candidate(1, 0, 0, 0));
        assert_eq!(
            check(&mut grid, &mut cook, &shrubs),
            Err(P9Error::OutputFull)
        );
        assert_eq!(cook.output.non_trees.len(), P9_NON_TREES_CAP);
        let exact = Scene(|x: i32, y: i32| {
            if (x | y) & 1 == 0 {
                candidate(3, 0, 0, 0)
            } else {
                HashGridCell8::default()
            }
        });
        check(&mut grid, &mut cook, &exact).unwrap();
        assert_eq!(cook.cost.trees, P9_TREES_CAP as u64);
        assert_eq!(cook.output.clusters.len(), P9_CLUSTERS_CAP);
        assert_eq!(
            cook.output.clusters[0].unpack_slot_q8(0),
            Some((0, 0, 0, 0))
        );
        let none = Scene(|_, _| HashGridCell8::default());
        check(&mut grid, &mut cook, &none).unwrap();
        assert_eq!(cook.cost.packed, 0);
        assert_eq!(cook.bytes(), bytes);
    }

    #[test]
    fn a_late_peak_must_not_reach_into_the_waiting_prefix() {
        let mut grid = P9V2Buffers::new();
        let mut cook = Cook::new();
        // A winner in the last page row precludes the cut. A winner in
        // the row below can reject three page cells. In the second row
        // below, 2048 + 92 - 512 is exactly the open tree radius.
        for (height, offset, unresolved) in [
            (63, 512, 4090),
            (64, 512, 4093),
            (65, 91, 4095),
            (65, 92, 4096),
            (65, 93, 4096),
            (66, 0, 4096),
        ] {
            let src = Scene(|x, y| {
                let mut c = Wall.sample(x, y);
                if (x, y) == (32, height) {
                    c.prio_lo = u16::MAX;
                    c.off_y_q8 = offset;
                }
                c
            });
            let want = Err(P9Error::HaloTooSmall {
                undecided: unresolved,
            });
            assert_eq!(check(&mut grid, &mut cook, &src), want);
            let c = cook.cost;
            assert!(!c.no_winner);
            assert_eq!(c.cut_cells > 0, height >= 64);
            assert_eq!(c.cut_closed, unresolved == 4096);
            assert!(c.cut_cells <= 368 && c.cut_slots <= 4416);
            assert_eq!(cook.solve_with::<false>([0, 0], &src), want);
            decisions(&grid, &cook);
            if c.cut_closed {
                assert_eq!(c.retry_visits, 0);
            } else {
                assert_eq!(c.retry_reads, cook.cost.retry_reads);
                assert_eq!(c.retry_draws, cook.cost.retry_draws);
                assert_eq!(
                    c.solve_visits() - cook.cost.solve_visits(),
                    u64::from(c.cut_cells + c.cut_slots)
                );
            }
        }
    }

    #[test]
    fn many_outside_winners_leave_the_same_dense_or_striped_interior() {
        let mut grid = P9V2Buffers::new();
        let mut cook = Cook::new();
        for stripes in [false, true] {
            let src = Scene(|x: i32, y: i32| {
                if stripes && y & 1 != 0 {
                    return HashGridCell8::default();
                }
                let mut c = Wall.sample(x, y);
                if y >= 66 && y % 3 == 0 && x % 3 == 0 {
                    c.prio_lo = u16::MAX;
                }
                c
            });
            let undecided = if stripes { 2048 } else { 4096 };
            assert_eq!(
                check(&mut grid, &mut cook, &src),
                Err(P9Error::HaloTooSmall { undecided })
            );
            assert!(grid.mis_rounds_used > 0);
            assert!(cook.cost.cut_closed && !cook.cost.no_winner);
            assert_eq!((cook.cost.cut_cells, cook.cost.retry_visits), (368, 0));
        }
        compare(&mut grid, &mut cook, [0, 0], SEED).unwrap();
        assert_eq!(cook.cost.cut_cells, 0);
    }
}
