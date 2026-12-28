//! Independent eight-edge copy-on-write experiment. A unique borrow rules out
//! replacing the live columns or advancing an unrelated edge during a read.
//! The producer still owes an independent save fence and generation seal.
use crate::age::{apply, Dense, Plan, Stage, SPANS};
use crate::{Check, BASE, EDGES, EXT, K, LOG, STRIPE, STRIPES, WIDE};
use std::mem::size_of;

pub(crate) const WINDOW: usize = STRIPE + 2 * K * EDGES;

#[repr(C, align(64))]
#[derive(Clone, Eq, PartialEq)]
pub(crate) struct Frozen {
    buf: [[u8; LOG]; EDGES],
    wide: Stage,
    epoch: u64,
    seq: [u64; EDGES],
    lens: [u8; EDGES],
    n: u32,
    used: u16,
    depth: u16,
    reserved: [u8; 168],
}
const _: () = assert!(size_of::<Frozen>() == 2048);

pub(crate) struct Cut<'a> {
    live: &'a mut Dense,
    frozen: &'a mut Frozen,
}

impl Frozen {
    /// Caller-owned, aligned save payload. Reuse only after the previous
    /// cut and every reader have retired.
    pub const fn empty() -> Self {
        Self {
            buf: [[0; LOG]; EDGES],
            wide: [crate::age::Overflow {
                hi: 0,
                row: [0; 3],
                flags: 0,
            }; WIDE],
            epoch: 0,
            seq: [0; EDGES],
            lens: [0; EDGES],
            n: 0,
            used: 0,
            depth: 0,
            reserved: [0; 168],
        }
    }
}

impl<'a> Cut<'a> {
    pub fn start(live: &'a mut Dense, n: usize, epoch: u64, frozen: &'a mut Frozen) -> Check<Self> {
        demand!(epoch > 0, "missing generation");
        live.opening(n)?;
        frozen.buf.fill([0; LOG]);
        frozen.wide = live.wide;
        frozen.epoch = epoch;
        frozen.seq.fill(0);
        frozen.lens.fill(0);
        frozen.n = n as u32;
        frozen.used = live.used as u16;
        frozen.depth = 0;
        frozen.reserved.fill(0);
        Ok(Self { live, frozen })
    }
    pub fn live(&self) -> &Dense {
        self.live
    }
    pub fn overflow(&self) -> (&Stage, usize) {
        (&self.frozen.wide, usize::from(self.frozen.used))
    }

    pub fn advance(
        &mut self,
        p: &Plan,
        epoch: u64,
        seq: u64,
        stage: &mut Stage,
        interrupt: Option<usize>,
    ) -> Check<()> {
        let j = self.validate(epoch)?;
        let h = &mut *self.frozen;
        demand!(
            j < EDGES
                && p.population() == h.n as usize
                && !p.pairs().is_empty()
                && seq > 0
                && (j == 0 || seq > h.seq[j - 1]),
            "drain before mutation"
        );
        let mut record = [0; LOG];
        let len = p.encode(&mut record)?;
        // Record, capacity and ordering are checked before any live write.
        // An interruption restores the live bytes and publishes no script.
        apply(self.live, p, stage, interrupt)?;
        h.buf[j] = record;
        h.lens[j] = len as u8;
        h.seq[j] = seq;
        h.depth += 1;
        Ok(())
    }

    pub fn retreat(&mut self, p: &Plan, epoch: u64, seq: u64, stage: &mut Stage) -> Check<()> {
        let j = self.validate(epoch)?.checked_sub(1).ok_or("empty cut")?;
        let h = &mut *self.frozen;
        let len = usize::from(h.lens[j]);
        demand!(
            seq == h.seq[j] && p.population() == h.n as usize,
            "not latest age edge"
        );
        let checked = Plan::decode(&h.buf[j][..len], p)?;
        apply(self.live, &checked.reversed(), stage, None)?;
        h.buf[j] = [0; LOG];
        h.seq[j] = 0;
        h.lens[j] = 0;
        h.depth -= 1;
        Ok(())
    }

    /// One arbitrary stripe. An intervening writer can advance again after
    /// the read returns. Leave the caller's output untouched on rejection.
    pub fn stripe(
        &self,
        epoch: u64,
        stripe: usize,
        window: &mut [u8; WINDOW],
        out: &mut [u8; STRIPE],
    ) -> Check<()> {
        let depth = self.validate(epoch)?;
        demand!(stripe < STRIPES, "stripe");
        let remote = stripe >= BASE / STRIPE;
        let a = if remote {
            stripe * STRIPE - BASE
        } else {
            stripe * STRIPE
        };
        let b = a + STRIPE;
        let mut radius = 0;
        if remote {
            for &len in &self.frozen.lens[..depth] {
                radius += (usize::from(len) - 8) / 12;
            }
        }
        let start = a.saturating_sub(radius);
        let end = if remote { (b + radius).min(EXT) } else { b };
        let x = &mut window[..end - start];
        let src = if remote {
            &self.live.ext
        } else {
            &self.live.base
        };
        x.copy_from_slice(&src[start..end]);
        let mut p = Plan::default();
        for j in (0..depth).rev() {
            self.parse(j, &mut p)?;
            if !remote {
                for e in p.pairs() {
                    let pos = usize::from(e.slot) - 1;
                    if (a..b).contains(&pos) {
                        x[pos - a] = e.base;
                    }
                }
                continue;
            }
            // Every survivor moves by at most k. Clipping the inverse to
            // this smaller interval keeps every necessary source in x.
            radius -= p.pairs().len();
            let left = a.saturating_sub(radius);
            let right = b + radius;
            let mut order = [0; SPANS];
            let count = p.ordered(&mut order);
            for &key in order[..count].iter().rev() {
                let s = p.shifts()[usize::from(key)];
                let lo = left.max(s.src as usize);
                let hi = right.min((s.src + s.n) as usize);
                if lo < hi {
                    let from = s.dst as usize + (lo - s.src as usize);
                    demand!(
                        start <= from && from + (hi - lo) <= end,
                        "outside the window"
                    );
                    x.copy_within(from - start..from - start + (hi - lo), lo - start);
                }
            }
            for e in p.pairs() {
                let i = e.drop as usize;
                if (left..right).contains(&i) {
                    x[i - start] = e.ext;
                }
            }
        }
        out.copy_from_slice(&x[a - start..b - start]);
        Ok(())
    }

    pub fn validate(&self, epoch: u64) -> Check<usize> {
        let h = &self.frozen;
        let depth = usize::from(h.depth);
        demand!(
            h.epoch == epoch
                && epoch > 0
                && depth <= EDGES
                && usize::from(h.used) <= WIDE
                && h.n as usize <= crate::MAX,
            "wrong cut"
        );
        for j in 0..depth {
            let len = usize::from(h.lens[j]);
            demand!(
                (20..=LOG).contains(&len)
                    && (len - 8).is_multiple_of(12)
                    && h.seq[j] > 0
                    && (j == 0 || h.seq[j] > h.seq[j - 1]),
                "invalid local record"
            );
        }
        Ok(depth)
    }

    fn parse(&self, j: usize, p: &mut Plan) -> Check<()> {
        let h = &self.frozen;
        p.parse_private(&h.buf[j][..usize::from(h.lens[j])], h.n as usize)
    }
}

// The old byte fits above the low 17 rank bits. Insertions carry no byte.
const RANK: u32 = (1 << 17) - 1;
const _: () = assert!(crate::MAX < RANK as usize);
#[derive(Default, Clone, Copy)]
struct Cursor {
    drop: [u32; K],
    gain: [u32; K],
    count: u8,
    removed: u8,
    added: u8,
    resident: u8,
}
#[derive(Default)]
pub(crate) struct Stream {
    cursors: [Cursor; EDGES],
    pub parts: usize,
}
fn insert(a: &mut [u32; K], mut i: usize, x: u32) {
    while i > 0 && (a[i - 1] & RANK) > (x & RANK) {
        a[i] = a[i - 1];
        i -= 1;
    }
    a[i] = x;
}

impl Stream {
    /// A contiguous sink for the host differential and copy benchmark.
    pub fn emit(&mut self, cut: &Cut<'_>, epoch: u64, out: &mut [u8]) -> Check<()> {
        demand!(out.len() == BASE + EXT, "save extent");
        let mut at = 0;
        self.visit(cut, epoch, |chunk| {
            out[at..at + chunk.len()].copy_from_slice(chunk);
            at += chunk.len();
            Ok(())
        })?;
        debug_assert_eq!(at, out.len());
        Ok(())
    }

    /// Hold the fence throughout. Validate before the first byte, then
    /// deliver each segment in order without a second dense image. A failed
    /// sink discards its unpublished prefix and retries from the beginning.
    pub fn visit(
        &mut self,
        cut: &Cut<'_>,
        epoch: u64,
        mut write: impl FnMut(&[u8]) -> Check<()>,
    ) -> Check<()> {
        let depth = cut.validate(epoch)?;
        let n = cut.frozen.n as usize;
        self.parts = 0;
        let mut p = Plan::default();
        for (i, c) in self.cursors[..depth].iter_mut().enumerate() {
            cut.parse(i, &mut p)?;
            c.removed = 0;
            c.added = 0;
            c.resident = 0;
            c.count = p.pairs().len() as u8;
            for (j, pair) in p.pairs().iter().enumerate() {
                insert(&mut c.drop, j, pair.drop | (u32::from(pair.ext) << 24));
                insert(&mut c.gain, j, pair.gain);
            }
        }
        // Each edge is sorted by Micro slot. Merge at most eight lists,
        // breaking ties in favor of the first edge to touch that slot.
        let mut resident = 0;
        loop {
            let mut next = BASE;
            let mut chosen = 0;
            let mut byte = 0;
            for (j, cursor) in self.cursors[..depth].iter().enumerate() {
                if cursor.resident == cursor.count {
                    continue;
                }
                let at = 12 * usize::from(cursor.resident);
                let row = &cut.frozen.buf[j][at..at + 3];
                let slot = usize::from(u16::from_le_bytes([row[0], row[1]])) - 1;
                if slot < next {
                    next = slot;
                    chosen = j;
                    byte = row[2];
                }
            }
            if next == BASE {
                break;
            }
            self.cursors[chosen].resident += 1;
            if next < resident {
                continue;
            }
            if next > resident {
                write(&cut.live.base[resident..next])?;
            }
            write(&[byte])?;
            resident = next + 1;
        }
        write(&cut.live.base[resident..])?;

        // Walk opening ranks forward through the chronology. A drop gives
        // its exact preimage. Otherwise clip at the next drop or insertion,
        // leaving a single contiguous copy. Cursors only move forward.
        let mut pos = 0;
        'piece: while pos < n {
            self.parts += 1;
            let mut rank = pos;
            let mut len = n - pos;
            for c in &mut self.cursors[..depth] {
                while c.removed < c.count
                    && ((c.drop[usize::from(c.removed)] & RANK) as usize) < rank
                {
                    c.removed += 1;
                }
                if c.removed < c.count {
                    let word = c.drop[usize::from(c.removed)];
                    let next = (word & RANK) as usize;
                    if next == rank {
                        write(&[(word >> 24) as u8])?;
                        pos += 1;
                        continue 'piece;
                    }
                    len = len.min(next - rank);
                }
                rank -= usize::from(c.removed);
                while c.added < c.count
                    && c.gain[usize::from(c.added)] as usize <= rank + usize::from(c.added)
                {
                    c.added += 1;
                }
                rank += usize::from(c.added);
                if c.added < c.count {
                    len = len.min(c.gain[usize::from(c.added)] as usize - rank);
                }
            }
            write(&cut.live.ext[rank..rank + len])?;
            pos += len;
        }
        write(&cut.live.ext[n..])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::age::Overflow;
    use crate::fixture::{add_wide, dense, draw, pairs_for, sample, straight};
    use crate::{MAX, MICRO};

    #[test]
    fn stripe_reads_on_every_edge_and_retreat() {
        let mut seed = 123456;
        let mut checks = 0;
        let mut window = [0; WINDOW];
        let mut dst = [0; STRIPE];
        for (mode, n) in [MAX, MAX, 1024, 63, 10, MAX].into_iter().enumerate() {
            let mut d = dense(n);
            add_wide(&mut d, 0, 328);
            add_wide(&mut d, BASE + n - 1, 255);
            let opening = d.clone();
            let mut save = crate::snapshot::Frozen::empty();
            let mut cut = Cut::start(&mut d, n, 1001, &mut save).unwrap();
            let mut history = Vec::new();
            let mut stage = [Overflow::default(); WIDE];
            let mut inspect = |cut: &Cut<'_>| {
                assert!(cut.overflow() == (&opening.wide, opening.used));
                // 37 is coprime to 200. Every stripe exactly once per cut.
                for i in (0..STRIPES).map(|i| (i * 37) % STRIPES) {
                    cut.stripe(1001, i, &mut window, &mut dst).unwrap();
                    let start = i * STRIPE;
                    let expected = if start < BASE {
                        &opening.base[start..]
                    } else {
                        &opening.ext[start - BASE..]
                    };
                    assert_eq!(dst, expected[..STRIPE]);
                    checks += 1;
                }
            };
            for turn in 1..=EDGES {
                let k = if mode == 5 {
                    1 + draw(&mut seed) % K
                } else {
                    K
                };
                let mut slots = sample(MICRO, k, &mut seed);
                slots.sort_unstable();
                let mut ds = sample(n, k, &mut seed);
                let mut es = sample(n, k, &mut seed);
                if mode <= 1 {
                    ds = (0..K).collect();
                    es = (n - K..n).collect();
                    if mode == 1 {
                        std::mem::swap(&mut ds, &mut es);
                    }
                }
                let p = Plan::new(n, &pairs_for(cut.live(), &slots, &ds, &es)).unwrap();
                cut.advance(&p, 1001, turn as u64, &mut stage, None)
                    .unwrap();
                inspect(&cut);
                history.push(p);
            }
            let snapshot = cut.frozen.clone();
            let live = cut.live().clone();
            let extra = history.last().unwrap();
            assert_eq!(
                cut.advance(extra, 1001, 9, &mut stage, None),
                Err("drain before mutation")
            );
            assert!(cut.retreat(extra, 1001, 7, &mut stage).is_err());
            assert!(cut.retreat(extra, 1002, 8, &mut stage).is_err());
            assert!(cut.retreat(&history[0], 1001, 8, &mut stage).is_err());
            assert!(*cut.frozen == snapshot && cut.live() == &live);
            for (i, p) in history.iter().enumerate().rev() {
                cut.retreat(p, 1001, i as u64 + 1, &mut stage).unwrap();
                inspect(&cut);
            }
            assert!(cut.live() == &opening);
        }
        assert_eq!(checks, 19200);
    }

    #[test]
    fn stream_composition() {
        let mut seed = 12345234;
        let mut out = vec![0; BASE + EXT];
        let mut stream = Stream::default();
        let mut peak = 0;
        for j in 0..128 {
            let n = if j < 64 {
                MAX
            } else {
                draw(&mut seed) % MAX + 1
            };
            let mut d = dense(n);
            let mut stage = [Overflow::default(); WIDE];
            let old = d.clone();
            let mut save = crate::snapshot::Frozen::empty();
            let mut cut = Cut::start(&mut d, n, 555, &mut save).unwrap();
            let mut total = 0;
            for i in 0..=EDGES {
                if i > 0 {
                    let k = (if j < 64 { K } else { 1 + draw(&mut seed) % K }).min(n);
                    let mut slots = sample(MICRO, k, &mut seed);
                    slots.sort_unstable();
                    let ds = sample(n, k, &mut seed);
                    let es = sample(n, k, &mut seed);
                    let p = Plan::new(n, &pairs_for(cut.live(), &slots, &ds, &es)).unwrap();
                    cut.advance(&p, 555, i as u64, &mut stage, None).unwrap();
                    total += k;
                }
                out.fill(99);
                stream.emit(&cut, 555, &mut out).unwrap();
                assert!(out[..BASE] == old.base && out[BASE..] == old.ext);
                peak = peak.max(stream.parts);
                assert!(stream.parts <= 3 * total + 1);
            }
        }
        assert_eq!(peak, 241);
    }

    #[test]
    fn ordered_sink_retry() {
        // Revisit the same two slots on all edges. The oldest opening
        // value is required even when the current occupant has changed.
        let mut d = dense(6);
        let initial = d.clone();
        let mut save = crate::snapshot::Frozen::empty();
        let mut cut = Cut::start(&mut d, 6, 3, &mut save).unwrap();
        let mut stage = [Overflow::default(); WIDE];
        let mut stream = Stream::default();
        for i in 1..=EDGES {
            let pairs = pairs_for(cut.live(), &[0, MICRO - 1], &[0, 5], &[2, 3]);
            cut.advance(
                &Plan::new(6, &pairs).unwrap(),
                3,
                i as u64,
                &mut stage,
                None,
            )
            .unwrap();
        }
        let closed = cut.live().clone();
        let mut parts = 0;
        let mut index = 0;
        stream
            .visit(&cut, 3, |chunk| {
                assert!(!chunk.is_empty());
                let source = if index < BASE {
                    &initial.base[index..]
                } else {
                    &initial.ext[index - BASE..]
                };
                assert_eq!(chunk, &source[..chunk.len()]);
                index += chunk.len();
                parts += 1;
                Ok(())
            })
            .unwrap();
        assert_eq!(index, BASE + EXT);
        assert!(parts <= 2 * 2 + 1 + stream.parts + 1);
        for stop in 0..parts {
            let mut offset = 0;
            let result = stream.visit(&cut, 3, |_| {
                if offset == stop {
                    return Err("sink full");
                }
                offset += 1;
                Ok(())
            });
            assert_eq!(result, Err("sink full"));
            assert!(cut.live() == &closed);
        }
        let mut out = vec![0; BASE + EXT];
        stream.emit(&cut, 3, &mut out).unwrap();
        assert!(out[..BASE] == initial.base && out[BASE..] == initial.ext);
    }

    #[test]
    fn shadow_refusals_leave_output_untouched() {
        let t = straight(true, true);
        let p = t.bind();
        let mut d = t.d.clone();
        let mut save = crate::snapshot::Frozen::empty();
        let mut cut = Cut::start(&mut d, MAX, 4, &mut save).unwrap();
        let mut stage = [Overflow::default(); WIDE];
        let opening = cut.frozen.clone();
        assert!(cut.advance(&p, 4, 0, &mut stage, None).is_err());
        assert!(cut.advance(&p, 5, 1, &mut stage, None).is_err());
        assert!(cut.retreat(&p, 4, 1, &mut stage).is_err());
        for stop in 0..=p.pairs().len() + p.shifts().len() + WIDE {
            assert_eq!(
                cut.advance(&p, 4, 1, &mut stage, Some(stop)),
                Err("interrupted")
            );
            assert!(*cut.frozen == opening && cut.live() == &t.d);
        }
        cut.advance(&p, 4, 72, &mut stage, None).unwrap();
        assert!(cut.advance(&p, 4, 72, &mut stage, None).is_err());
        let snapshot = cut.frozen.clone();
        let mut out = [19; STRIPE];
        let mut image = vec![19; BASE + EXT];
        let mut window = [0; WINDOW];
        let mut stream = Stream::default();
        assert!(cut.stripe(5, 50, &mut window, &mut out).is_err());
        assert!(cut.stripe(4, STRIPES, &mut window, &mut out).is_err());
        assert!(stream.emit(&cut, 4, &mut image[1..]).is_err());
        assert!(stream.emit(&cut, 5, &mut image).is_err());
        let invalid: &[fn(&mut Frozen)] = &[
            |h| h.lens[0] = 0,
            |h| h.lens[0] = 255,
            |h| h.seq[0] = 0,
            |h| h.depth = 9,
            |h| h.n = u32::MAX,
            |h| h.used = 129,
            |h| h.buf[0][4..8].copy_from_slice(&(MAX as u32).to_le_bytes()),
            |h| h.buf[0][127] ^= 1,
        ];
        for change in invalid {
            *cut.frozen = snapshot.clone();
            change(cut.frozen);
            assert!(cut.stripe(4, 50, &mut window, &mut out).is_err());
            assert!(stream.emit(&cut, 4, &mut image).is_err());
            assert_eq!(out, [19; STRIPE]);
            assert!(image.iter().all(|&b| b == 19));
        }
    }
}
