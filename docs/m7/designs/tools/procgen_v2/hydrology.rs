//! BI8b/BI9, offline edits to a 128² page with the same outlets as P8.
//!
//! For each non-outlet, take the least adjacent (level, distance, cell), then lift its
//! first two components over the bed. Lift to (bed, 0) if bed > level, otherwise to
//! (level, distance + 1). This map is monotone and strictly increases its input.
//! Every D8 arrow therefore certifies a finite path to an outlet. On raising a bed
//! above its level, remove certificates following that cell. The remaining paths
//! are feasible upper bounds even when the batch also lowers beds. Decreases can
//! escape the old watershed. Settle from the unbroken boundary and changed outlets,
//! following every improving arc, then redo direction ties in the one-cell rim.
//!
//! Flow is a different dependency graph. For each changed arrow invalidate *both*
//! targets, then close under the new arrows. Nothing outside that set receives a
//! changed contribution. Kahn on the induced forest can reuse all incoming sums
//! from outside. No spatial cutoff or tolerance is involved.

use super::*;

pub(super) const DIST_SHIFT: u32 = 15;
pub(super) const FLOW_MASK: u32 = (1 << DIST_SHIFT) - 1;
const DIST_MASK: u32 = (1 << 14) - 1;
const DIRTY: u32 = 1 << 31;
const UNSET: u32 = 1 << 30;
const QUEUED: u32 = 1 << 29;
const SLOTS: usize = P8_N / 16;
const _: () = assert!(P8_N <= FLOW_MASK as usize && P8_N - 1 <= DIST_MASK as usize);
const _: () = assert!(SLOTS == 1024 && (DIST_MASK << DIST_SHIFT) < QUEUED);

type Label = (i32, u32);

fn lift(bed: i32, (level, distance): Label) -> Label {
    if bed > level {
        (bed, 0)
    } else {
        (level, distance + 1)
    }
}

#[inline]
fn neighbors(i: usize) -> impl Iterator<Item = (usize, u8)> {
    let (x, y) = (i % P8_W, i / P8_W);
    (0..8).filter_map(move |d| {
        let x = x.wrapping_add_signed(P8_D8_DX[d]);
        let y = y.wrapping_add_signed(P8_D8_DY[d]);
        (x < P8_W && y < P8_H).then(|| (y * P8_W + x, d as u8))
    })
}

#[inline]
fn target(i: usize, d: u8) -> Option<usize> {
    (d < 8).then(|| {
        // Only non-outlets have arrows and they are strictly inside the page.
        (i as isize + P8_D8_DY[d as usize] * P8_W as isize + P8_D8_DX[d as usize]) as usize
    })
}

#[derive(Clone, Copy, Debug)]
struct Edit {
    cell: usize,
    from: i32,
    to: i32,
}

#[derive(Default, Debug, PartialEq, Eq, Clone, Copy)]
struct Repair {
    labels: usize,
    directions: usize,
    sums: usize,
    rebuild: bool,
}

struct Page {
    terrain: P8Terrain,
    water: P8Flood<u16>,
    generation: u64,
}

impl Page {
    fn new(terrain: P8Terrain) -> Self {
        let mut water = P8Flood::new();
        water.flood::<true>(&terrain);
        Self {
            terrain,
            water,
            generation: 1,
        }
    }

    // Terrain and strokes are caller inputs. Include Vec descriptors, padding,
    // generation and the two-ended queue's cursor record, even on fallback.
    fn worker_bytes(&self) -> usize {
        self.water.plane_bytes()
            + size_of_val(&self.water)
            + size_of_val(&self.generation)
            + size_of::<Frontier<'static>>()
    }

    #[inline]
    fn label(&self, i: usize) -> Label {
        let word = self.water.dist_or_accum_u32[i];
        (self.water.filled_i32[i], (word >> DIST_SHIFT) & DIST_MASK)
    }

    #[inline]
    fn flow(&self, i: usize) -> u32 {
        self.water.dist_or_accum_u32[i] & FLOW_MASK
    }

    // The caller supplies a canonical batch for one generation. A stale, repeated,
    // unsorted, out-of-page or protected edit leaves the entire image untouched.
    fn stage(&mut self, generation: u64, edits: &[Edit]) -> Result<(), &'static str> {
        if self.generation.checked_add(1) != Some(generation) {
            return Err("generation");
        }
        if edits.is_empty() || !edits.windows(2).all(|w| w[0].cell < w[1].cell) {
            return Err("edit order");
        }
        for e in edits {
            if self.terrain.h_raw.get(e.cell) != Some(&e.from)
                || self.terrain.lake_outlets.contains(&e.cell)
            {
                return Err("bed or lock");
            }
        }
        for e in edits {
            self.terrain.h_raw[e.cell] = e.to;
        }
        Ok(())
    }

    fn apply(&mut self, generation: u64, edits: &[Edit]) -> Result<Repair, &'static str> {
        self.stage(generation, edits)?;
        // Everything after validation operates on this worker's private image.
        // Exhaustion at any phase reuses the same buffers for the full solve.
        let mut result = Repair::default();
        if edits.len() > SLOTS || !Frontier::new(self).repair(edits, &mut result) {
            self.water.flood::<true>(&self.terrain);
            result.rebuild = true;
        }
        self.generation = generation;
        Ok(result)
    }
}

// Reuse the dense flood's 2,048 B visited vector. The journal grows from the left,
// the binary heap from the right. The two lengths are scalar loop cursors.
// A dirty cell's accumulator is dead until Kahn, so it can hold the heap index.
struct Frontier<'a> {
    page: &'a mut Page,
    count: usize,
    pending: usize,
}

impl<'a> Frontier<'a> {
    fn new(page: &'a mut Page) -> Self {
        Self {
            page,
            count: 0,
            pending: 0,
        }
    }

    fn slot(&self, k: usize) -> usize {
        ((self.page.water.visited_bits[k / 4] >> ((k % 4) * 16)) & 0xffff) as usize
    }

    fn put(&mut self, k: usize, cell: usize) {
        let shift = (k % 4) * 16;
        let word = &mut self.page.water.visited_bits[k / 4];
        *word = (*word & !(0xffff << shift)) | ((cell as u64) << shift);
    }

    fn word(&self, i: usize) -> u32 {
        self.page.water.dist_or_accum_u32[i]
    }

    fn mark(&mut self, i: usize, state: u32) -> bool {
        if self.word(i) & DIRTY == 0 {
            if self.count + self.pending == SLOTS {
                return false;
            }
            self.put(self.count, i);
            self.count += 1;
            self.page.water.dist_or_accum_u32[i] |= DIRTY | state;
        }
        true
    }

    fn heap(&self, k: usize) -> usize {
        self.slot(SLOTS - 1 - k)
    }

    fn place(&mut self, k: usize, i: usize) {
        self.put(SLOTS - 1 - k, i);
        self.page.water.dist_or_accum_u32[i] = (self.word(i) & !FLOW_MASK) | k as u32;
    }

    fn rank(&self, i: usize) -> (Label, usize) {
        (self.page.label(i), i)
    }

    fn offer(&mut self, i: usize, value: Label) -> bool {
        let word = self.word(i);
        if word & UNSET == 0 && self.page.label(i) <= value {
            return true;
        }
        if !self.mark(i, 0) {
            return false;
        }
        let mut k = if word & QUEUED == 0 {
            if self.count + self.pending == SLOTS {
                return false;
            }
            self.pending += 1;
            self.pending - 1
        } else {
            (word & FLOW_MASK) as usize
        };
        debug_assert!(value.1 <= DIST_MASK);
        self.page.water.filled_i32[i] = value.0;
        self.page.water.dist_or_accum_u32[i] = DIRTY | QUEUED | (value.1 << DIST_SHIFT);
        while k > 0 {
            let parent = (k - 1) / 2;
            let p = self.heap(parent);
            if self.rank(p) <= (value, i) {
                break;
            }
            self.place(k, p);
            k = parent;
        }
        self.place(k, i);
        true
    }

    fn pop(&mut self) -> usize {
        let i = self.heap(0);
        self.page.water.dist_or_accum_u32[i] &= !QUEUED;
        self.pending -= 1;
        if self.pending > 0 {
            let tail = self.heap(self.pending);
            let mut k = 0;
            while 2 * k + 1 < self.pending {
                let mut child = 2 * k + 1;
                if child + 1 < self.pending && self.rank(self.heap(child + 1)) < self.rank(self.heap(child))
                {
                    child += 1;
                }
                let c = self.heap(child);
                if self.rank(tail) <= self.rank(c) {
                    break;
                }
                self.place(k, c);
                k = child;
            }
            self.place(k, tail);
        }
        i
    }

    fn outlet(&self, i: usize) -> bool {
        p8_is_outlet(i, &self.page.terrain.lake_outlets)
    }

    fn arrow(&self, i: usize) -> Option<usize> {
        target(i, self.page.water.outflow[i].dir())
    }

    fn repair(&mut self, edits: &[Edit], result: &mut Repair) -> bool {
        let mut ceiling = i32::MIN;
        for e in edits {
            if e.to > self.page.label(e.cell).0 {
                ceiling = ceiling.max(e.to);
                if !self.mark(e.cell, UNSET) {
                    return false;
                }
            }
        }
        // Traverse the reverse of the OLD arrows. Every old path repaired over
        // raised beds has new level <= max(old level, ceiling). At the first
        // strictly higher step the lift still resets the distance to zero, so
        // the entire upstream proof survives. Equality must not stop a flat.
        let mut k = 0;
        while k < self.count {
            let i = self.slot(k);
            k += 1;
            for (j, _) in neighbors(i) {
                if self.arrow(j) == Some(i) && self.page.label(j).0 <= ceiling && !self.mark(j, UNSET) {
                    return false;
                }
            }
        }
        // A submerged bed with distance > 0 still lifts its predecessor to the
        // same pair, even at exact equality. No work unless another path changes.
        for e in edits {
            if e.to < e.from && self.page.label(e.cell).1 == 0 && !self.mark(e.cell, UNSET) {
                return false;
            }
        }
        for k in 0..self.count {
            let i = self.slot(k);
            let bed = self.page.terrain.h_raw[i];
            let seed = if self.outlet(i) {
                Some((bed, 0))
            } else {
                neighbors(i)
                    .filter(|&(j, _)| self.word(j) & DIRTY == 0)
                    .map(|(j, _)| self.page.label(j))
                    .min()
                    .map(|p| lift(bed, p))
            };
            if let Some(value) = seed {
                if !self.offer(i, value) {
                    return false;
                }
            }
        }
        while self.pending != 0 {
            let i = self.pop();
            let label = self.page.label(i);
            for (j, _) in neighbors(i) {
                if !self.outlet(j) && !self.offer(j, lift(self.page.terrain.h_raw[j], label)) {
                    return false;
                }
            }
        }
        result.labels = self.count;
        for k in 0..result.labels {
            let i = self.slot(k);
            debug_assert_eq!(self.word(i) & (UNSET | QUEUED), 0);
            for (j, _) in neighbors(i) {
                if !self.mark(j, 0) {
                    return false;
                }
            }
        }
        result.directions = self.count;
        for k in 0..result.directions {
            let i = self.slot(k);
            if !self.outlet(i) {
                let (j, d) = neighbors(i).min_by_key(|&(j, _)| self.rank(j)).unwrap();
                debug_assert!(self.page.label(j) < self.page.label(i));
                let old = self.arrow(i).unwrap();
                if old != j && !self.mark(old, 0) {
                    return false;
                }
                self.page.water.outflow[i].set_dir(d);
            }
        }
        // All changed arrows' new targets, plus paths to their outlets. This
        // also includes every cell whose accumulator held a queue position.
        k = 0;
        while k < self.count {
            if let Some(j) = self.arrow(self.slot(k)) {
                if !self.mark(j, 0) {
                    return false;
                }
            }
            k += 1;
        }
        result.sums = self.count;
        self.accumulate();
        true
    }

    fn accumulate(&mut self) {
        for k in 0..self.count {
            let i = self.slot(k);
            let mut sum = 1;
            for (j, _) in neighbors(i) {
                if self.arrow(j) == Some(i) {
                    if self.word(j) & DIRTY != 0 {
                        self.page.water.outflow[i].inc_indeg();
                    } else {
                        sum += self.page.flow(j);
                    }
                }
            }
            self.page.water.dist_or_accum_u32[i] = (self.word(i) & !FLOW_MASK) | sum;
        }
        for k in 0..self.count {
            let mut i = self.slot(k);
            if self.word(i) & DIRTY == 0 || self.page.water.outflow[i].indeg() != 0 {
                continue;
            }
            loop {
                self.page.water.dist_or_accum_u32[i] &= !DIRTY;
                let Some(j) = self.arrow(i) else { break };
                self.page.water.dist_or_accum_u32[j] += self.page.flow(i);
                if self.page.water.outflow[j].dec_indeg() != 0 {
                    break;
                }
                i = j;
            }
        }
    }
}

const FORD: usize = 64 * P8_W + 10;
const SILL: usize = FORD - 7;
const M: i32 = 1 << 16;
const WADE: u32 = M as u32 / 2;
const DECK: i32 = 3 * M;

// A cook-time probe is a static input to WS1. BI6/IS7 still own live water and
// WS2 owns route grants. Catchment cells are not a water speed or discharge.
#[derive(PartialEq, Eq, Debug, Clone, Copy)]
struct Probe {
    bed: i32,
    level: i32,
    flow: u32,
    d8: u8,
}

impl Probe {
    fn dry_enough(self, max_depth: u32) -> bool {
        debug_assert!(self.level >= self.bed);
        self.level.abs_diff(self.bed) <= max_depth
    }

    fn bridge_clear(self, deck: i32) -> bool {
        self.level < deck
    }
}

fn ford_terrain() -> P8Terrain {
    let mut bed = vec![12 * M; P8_N];
    bed[FORD - 10] = M;
    bed[FORD - 9..=FORD].fill(2 * M);
    bed[SILL] = 2 * M + M / 4;
    P8Terrain {
        w: P8_W,
        h: P8_H,
        h_raw: bed,
        lake_outlets: P8_LAKE_OUTLETS,
    }
}

fn sill_edits() -> [Edit; 2] {
    let (low, high) = (2 * M + M / 4, 4 * M);
    [
        Edit {
            cell: SILL,
            from: low,
            to: high,
        },
        Edit {
            cell: SILL,
            from: high,
            to: low,
        },
    ]
}

/// Sister fixture with a bank above the low sill and below the raised sill.
/// The consumer reads 2 m samples. Emit one exclusion bit per 4 m scatter
/// cell if any of its four samples is wet. The channel is wet throughout.
/// Only interior cells of this page change, so no adjacent halo is affected.
pub(super) fn bank_masks() -> [[u64; P9_PAGE]; 3] {
    const _: () = assert!(P9_PAGE == 64 && P8_W == 2 * P9_PAGE && P8_H == P8_W);
    let mut terrain = ford_terrain();
    terrain.h_raw[FORD + 1..=FORD + 25].fill(2 * M);
    for y in 65..=82 {
        terrain.h_raw[y * P8_W + 34..=y * P8_W + 55].fill(3 * M);
    }
    let mut p = Page::new(terrain);
    let mut heap = P8BaselineBuffers::new();
    let mut masks = [[0; P9_PAGE]; 3];
    for (step, rows) in masks.iter_mut().enumerate() {
        if step > 0 {
            p.apply(p.generation + 1, &[sill_edits()[step - 1]]).unwrap();
        }
        check(&p, &mut heap);
        for i in 0..P8_N {
            if p.label(i).0 > p.terrain.h_raw[i] {
                rows[i / P8_W / 2] |= 1 << (i % P8_W / 2);
            }
        }
    }
    masks
}

fn probe(page: &Page) -> Probe {
    Probe {
        bed: page.terrain.h_raw[FORD],
        level: page.label(FORD).0,
        flow: page.flow(FORD),
        d8: page.water.outflow[FORD].dir(),
    }
}

// Full, independent heap + FIFO, reverse drainage order. Compare even the flat
// distance that the ordinary P8 output discards and the temporary high bits.
fn check(page: &Page, reference: &mut P8BaselineBuffers) {
    reference.run(&page.terrain);
    for i in 0..P8_N {
        let want = (
            reference.filled_i32[i],
            reference.dist[i],
            reference.d8[i],
            reference.accum_u32[i],
        );
        let got = (
            page.label(i).0,
            page.label(i).1,
            page.water.outflow[i].dir_indeg,
            page.flow(i),
        );
        assert_eq!(want, got, "generation {} cell {i}", page.generation);
        assert_eq!(page.water.dist_or_accum_u32[i] & (DIRTY | QUEUED | UNSET), 0);
    }
}

/// JSON fixture for the directed 2 → 0 approach of the district. No timing or
/// machine-dependent metadata. Report a row only after checking the whole cut.
pub fn ford_history() {
    use std::fmt::Write;
    let mut page = Page::new(ford_terrain());
    let mut reference = P8BaselineBuffers::new();
    let (mut rows, mut probes) = (String::new(), String::new());
    let edits = sill_edits();
    for g in 1..=3 {
        if g != 1 {
            let report = page.apply(g, &[edits[g as usize - 2]]).unwrap();
            assert!(!report.rebuild);
            rows.push(',');
            probes.push(',');
        }
        check(&page, &mut reference);
        let p = probe(&page);
        write!(rows, "[{g},1,{}]", u8::from(p.dry_enough(WADE))).unwrap();
        write!(
            probes,
            r#"{{"generation":{g},"bed_q16":{},"level_q16":{},"catchment":{},"d8":{},"sill_q16":{},"bridge_clear":{}}}"#,
            p.bed, p.level, p.flow, p.d8, page.terrain.h_raw[SILL], p.bridge_clear(DECK)
        ).unwrap();
    }
    println!(
        r#"{{"schema_version":1,"edge":1,"from":2,"to":0,"cost":1,"max_depth_q16":{WADE},"deck_q16":{DECK},"history":[{rows}],"probes":[{probes}]}}"#
    );
}

fn basin() -> P8Terrain {
    let mut t = ford_terrain();
    for i in 0..P8_N {
        t.h_raw[i] = if p8_is_outlet(i, &t.lake_outlets) {
            8 * M
        } else {
            M
        };
    }
    t.h_raw[FORD - 10] = 2 * M;
    t
}

fn natural_edits(t: &P8Terrain) -> Vec<Vec<Edit>> {
    let mut edits = Vec::new();
    let mut rng = crate::SplitMix64::new(0x5a99_b180);
    for step in 0..16 {
        let x = 1 + rng.next_u32() as usize % (P8_W - 4);
        let y = 1 + rng.next_u32() as usize % (P8_H - 4);
        let mut stroke = Vec::new();
        for offset in 0..9 {
            let cell = (y + offset / 3) * P8_W + x + offset % 3;
            if !t.lake_outlets.contains(&cell) {
                let from = t.h_raw[cell];
                let delta = if step % 2 == 0 { M / 4 } else { -M / 4 };
                stroke.push(Edit {
                    cell,
                    from,
                    to: from + delta,
                });
            }
        }
        let undo = stroke
            .iter()
            .map(|e| Edit {
                cell: e.cell,
                from: e.to,
                to: e.from,
            })
            .collect();
        edits.extend([stroke, undo]);
    }
    edits
}

// Equal work at the interface. Include the initial solve and stage the same
// validated edits in both arms. Return a crossing observation at every cut,
// expose all three output planes to the optimizer barrier, and check each
// full image independently outside the timer. Each trace undoes its edits.
fn replay<const LOCAL: bool>(p: &mut Page, trace: &[Vec<Edit>]) -> u64 {
    p.generation = 1;
    // Both arms produce the same retained distance + sum plane on every cut.
    p.water.flood::<true>(&p.terrain);
    let observe = |p: &Page| {
        std::hint::black_box(&p.water);
        (u64::from(p.water.filled_i32[FORD] as u32) << 32) | u64::from(p.flow(FORD))
    };
    let mut acc = observe(p);
    for edits in trace {
        if LOCAL {
            p.apply(p.generation + 1, edits).unwrap();
        } else {
            p.stage(p.generation + 1, edits).unwrap();
            p.water.flood::<true>(&p.terrain);
            p.generation += 1;
        }
        acc = acc.rotate_left(9) ^ observe(p);
    }
    acc
}

fn score(name: &str, terrain: P8Terrain, trace: Vec<Vec<Edit>>) -> String {
    let mut fresh = Page::new(terrain.clone());
    let mut local = Page::new(terrain);
    let mut heap = P8BaselineBuffers::new();
    let mut ordinary = P8V2Buffers::new();
    let mut h = Fnv1a64::new();
    let (mut rebuilds, mut labels, mut directions, mut sums) = (0, 0, 0, 0);
    for generation in 1..=trace.len() + 1 {
        if generation > 1 {
            let r = local.apply(generation as u64, &trace[generation - 2]).unwrap();
            if r.rebuild {
                rebuilds += 1;
            } else {
                labels += r.labels;
                directions += r.directions;
                sums += r.sums;
            }
        }
        check(&local, &mut heap);
        ordinary.run(&local.terrain);
        assert_eq!(heap.mismatches(&ordinary), 0);
        fresh.water.run(&local.terrain);
        assert_eq!(fresh.water.outflow, ordinary.outflow);
        assert_eq!(fresh.water.filled_i32, ordinary.filled_i32);
        assert_eq!(fresh.water.dist_or_accum_u32, ordinary.dist_or_accum_u32);
        fresh.water.flood::<true>(&local.terrain);
        assert_eq!(fresh.water.outflow, local.water.outflow);
        assert_eq!(fresh.water.filled_i32, local.water.filled_i32);
        assert_eq!(fresh.water.dist_or_accum_u32, local.water.dist_or_accum_u32);
        h.write_u64(local.generation);
        for i in 0..P8_N {
            h.write_i32(local.terrain.h_raw[i]);
            h.write_i32(local.label(i).0);
            h.write_u32(local.label(i).1);
            h.write_u8(local.water.outflow[i].dir());
            h.write_u32(local.flow(i));
        }
    }
    assert_eq!(fresh.terrain.h_raw, local.terrain.h_raw);
    let (full_us, local_us, a, b) = measure_pair_us(
        1,
        2,
        || replay::<false>(&mut fresh, &trace),
        || replay::<true>(&mut local, &trace),
    );
    assert_eq!(a, b);
    assert_eq!(fresh.water.bytes(), local.water.bytes());
    assert!(local.worker_bytes() <= 149_780);
    format!(
        concat!(
            r#"{{"case":"{}","edits":{},"cells_per_page":{},"worker_bytes":{},"rebuilds":{},"#,
            r#""local_labels":{},"local_directions":{},"local_sums":{},"digest":"0x{:016x}","#,
            r#""full_trace_us":{:.3},"repair_trace_us":{:.3}}}"#
        ),
        name,
        trace.len(),
        P8_N,
        local.worker_bytes(),
        rebuilds,
        labels,
        directions,
        sums,
        h.finish(),
        full_us,
        local_us
    )
}

/// Independent run so the published P1..P12 scorecard retains its original fixtures.
pub fn benchmark() {
    let natural = p8_build_terrain(0x5A99_0008_2008_0008);
    let strokes = natural_edits(&natural);
    let changes = sill_edits().map(|e| vec![e]);
    let gap = FORD - 10;
    let surge = vec![
        vec![Edit {
            cell: gap,
            from: 2 * M,
            to: 4 * M,
        }],
        vec![Edit {
            cell: gap,
            from: 4 * M,
            to: 2 * M,
        }],
    ];
    let results = [
        score(
            "ford",
            ford_terrain(),
            changes.into_iter().cycle().take(32).collect(),
        ),
        score("strokes", natural, strokes),
        score("basin", basin(), surge),
    ];
    println!(
        r#"{{"schema_version":1,"baseline":"P8 full radix flood","includes_initial":true,"traces":[{}]}}"#,
        results.join(",")
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(p: &Page, cell: usize, to: i32) -> Edit {
        Edit {
            cell,
            from: p.terrain.h_raw[cell],
            to,
        }
    }

    #[test]
    fn ford_and_submerged_bed_are_different_dependencies() {
        let mut p = Page::new(ford_terrain());
        let mut heap = P8BaselineBuffers::new();
        assert_eq!(p.worker_bytes(), 149_776);
        let clear = probe(&p);
        assert!(clear.dry_enough(WADE) && clear.bridge_clear(DECK));
        for (i, e) in sill_edits().into_iter().enumerate() {
            let r = p.apply(p.generation + 1, &[e]).unwrap();
            check(&p, &mut heap);
            let changed = probe(&p);
            assert!(!r.rebuild && r.labels < P8_W);
            assert_eq!(changed.dry_enough(WADE), i == 1);
            assert_eq!(changed.bridge_clear(DECK), i == 1);
            assert_eq!(changed.bed, clear.bed);
        }
        assert_eq!(probe(&p), clear);

        // Crossing depth can change even when no water or direction label changes.
        let threshold = clear.level - WADE as i32;
        for to in [threshold, threshold - 1, i32::MIN] {
            let r = p.apply(p.generation + 1, &[edit(&p, FORD, to)]).unwrap();
            check(&p, &mut heap);
            assert_eq!(r, Repair::default());
            assert_eq!(probe(&p).dry_enough(WADE), to == threshold);
        }
        let extreme = Probe {
            bed: i32::MIN,
            level: i32::MAX,
            ..clear
        };
        assert!(!extreme.dry_enough(u32::MAX - 1) && extreme.dry_enough(u32::MAX));
        assert!(!extreme.bridge_clear(i32::MAX));
    }

    #[test]
    fn a_one_lsb_spill_change_moves_a_flat_divide_far_beyond_the_edit() {
        let mut t = ford_terrain();
        let start = FORD - 10;
        let east = start + P8_W - 1;
        t.h_raw[start..=east].fill(-M);
        let mut p = Page::new(t);
        let mut heap = P8BaselineBuffers::new();
        let far = start + 48;
        let saved = p.water.dist_or_accum_u32.clone();
        let directions = p.water.outflow.clone();
        assert_eq!(p.water.outflow[far].dir(), 6);
        assert_eq!(p.label(far), (-M, 48));
        for to in [-M + 1, -M] {
            let r = p.apply(p.generation + 1, &[edit(&p, start, to)]).unwrap();
            check(&p, &mut heap);
            assert!(!r.rebuild && r.labels >= 64);
            if to != -M {
                assert_eq!(p.label(far), (-M, 79));
                assert_eq!(p.water.outflow[far].dir(), 2);
                assert_ne!(saved[east], p.water.dist_or_accum_u32[east]);
            }
        }
        assert_eq!(p.water.dist_or_accum_u32, saved);
        assert_eq!(p.water.outflow, directions);
    }

    #[test]
    fn every_gray_code_edit_of_a_three_by_three_basin_matches_a_fresh_heap() {
        let mut t = ford_terrain();
        let patch: [usize; 9] = std::array::from_fn(|k| FORD + (k / 3) * P8_W + k % 3);
        for i in patch {
            t.h_raw[i] = i32::MIN;
        }
        let mut p = Page::new(t);
        let mut heap = P8BaselineBuffers::new();
        for step in 1u32..=512 {
            let k = (step.trailing_zeros() as usize).min(8);
            let i = patch[k];
            let to = !p.terrain.h_raw[i];
            p.apply(p.generation + 1, &[edit(&p, i, to)]).unwrap();
            check(&p, &mut heap);
        }
        assert!(patch.iter().all(|&i| p.terrain.h_raw[i] == i32::MIN));
    }

    #[test]
    fn mixed_signed_batches_change_lakesheds_without_editing_protected_outlets() {
        let mut p = Page::new(p8_build_terrain(u64::MAX));
        let mut heap = P8BaselineBuffers::new();
        let mut rng = crate::SplitMix64::new(7);
        let mut local = 0;
        for step in 0..256 {
            let mut edits = Vec::new();
            for _ in 0..=step % 7 {
                let i = rng.next_u64() as usize % P8_N;
                if !P8_LAKE_OUTLETS.contains(&i) {
                    let value = if step % 2 == 0 {
                        rng.next_u64() as i32
                    } else {
                        p.label(i).0.saturating_add((rng.next_u64() % 3) as i32 - 1)
                    };
                    edits.push(edit(&p, i, value));
                }
            }
            edits.sort_unstable_by_key(|e| e.cell);
            edits.dedup_by_key(|e| e.cell);
            if !edits.is_empty() {
                let r = p.apply(p.generation + 1, &edits).unwrap();
                local += usize::from(!r.rebuild);
                check(&p, &mut heap);
            }
        }
        assert!(local > 128);
    }

    #[test]
    fn rejected_batches_cannot_publish_a_partial_edit() {
        let mut p = Page::new(ford_terrain());
        let mut heap = P8BaselineBuffers::new();
        let original = p.terrain.h_raw.clone();
        let a = sill_edits()[0];
        let b = edit(&p, FORD, i32::MAX);
        let bad = Edit { cell: P8_N, ..b };
        let protected = edit(&p, P8_LAKE_OUTLETS[1], 0);
        for batch in [
            &[a, a][..],
            &[b, a],
            &[a, bad],
            &[a, protected],
            &[a, Edit { from: 0, ..b }],
            &[],
        ] {
            assert!(p.apply(2, batch).is_err());
            assert_eq!((p.generation, &p.terrain.h_raw), (1, &original));
            check(&p, &mut heap);
        }
        assert_eq!(p.apply(1, &[a]), Err("generation"));
        p.generation = u64::MAX;
        assert_eq!(p.apply(0, &[a]), Err("generation"));
        assert_eq!(p.terrain.h_raw, original);
    }

    #[test]
    fn dense_fallback_discards_partial_queue_and_restores_the_next_sparse_edit() {
        let mut t = ford_terrain();
        t.h_raw.fill(0);
        let mut p = Page::new(t);
        let mut heap = P8BaselineBuffers::new();
        // Isolated spikes all need heap slots alongside the journal.
        let edits: Vec<_> = (0..=SLOTS / 2)
            .map(|i| edit(&p, (1 + i / 32 * 2) * P8_W + 1 + i % 32 * 2, i32::MAX))
            .collect();
        assert!(p.apply(2, &edits).unwrap().rebuild);
        check(&p, &mut heap);
        let e = edit(&p, edits[0].cell, i32::MAX - 1);
        assert!(!p.apply(3, &[e]).unwrap().rebuild);
        check(&p, &mut heap);

        // Trigger a second exhaustion after labels have settled, in the D8 rim.
        let smaller: Vec<_> = edits[1..300]
            .iter()
            .map(|e| edit(&p, e.cell, i32::MAX - 1))
            .collect();
        let r = p.apply(4, &smaller).unwrap();
        assert!(r.rebuild && r.labels > 0);
        check(&p, &mut heap);

        // A one-cell edit near the head of a winding channel fits the heap
        // and D8 rim. Following contributions to the outlet alone exceeds
        // the journal. No old queue position may escape into the final sum.
        let mut t = ford_terrain();
        t.h_raw.fill(i32::MAX);
        let mut h = 0;
        let mut cut = |x, y| {
            h -= 2;
            t.h_raw[y * P8_W + x] = h;
        };
        for row in 0..10 {
            let y = 3 + 3 * row;
            let even = row % 2 == 0;
            for x in 2..=125 {
                cut(if even { x } else { 127 - x }, y);
            }
            if row < 9 {
                let x = if even { 125 } else { 2 };
                cut(x, y + 1);
                cut(x, y + 2);
            }
        }
        cut(1, 30);
        cut(0, 30);
        let mut p = Page::new(t);
        let e = edit(&p, 3 * P8_W + 2, -1);
        let r = p.apply(2, &[e]).unwrap();
        assert!(r.rebuild && r.directions > 0 && r.sums == 0);
        check(&p, &mut heap);
        let e = edit(&p, 30 * P8_W, h - 1);
        assert!(!p.apply(3, &[e]).unwrap().rebuild);
        check(&p, &mut heap);
    }
}
