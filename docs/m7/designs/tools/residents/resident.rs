// D24 CompactReverseMap v1 private rebuild. See README for scope and budgets.
#![forbid(unsafe_code)]
use std::hint::black_box;
include!("radix.rs");
use std::time::Instant;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Hot {
    other: [u8; 12],
    id: u32,
}
const _: () = assert!(size_of::<Hot>() == 16);
const MUL: u32 = 0x9E3779B9;
#[inline(always)]
fn hash(id: u32) -> u32 {
    let x = id.wrapping_mul(MUL);
    x ^ (x >> 16)
}
#[inline(always)]
fn home<const M: usize>(h: u32) -> usize {
    ((h as u64 * M as u64) >> 32) as usize
}

struct Table<const M: usize>(Vec<u8>);
impl<const M: usize> Table<M> {
    const B: usize = if M == 30208 { 16 } else { 18 };
    const MASK: u32 = (1 << (Self::B - 1)) - 1;
    const CAP: usize = if M == 30208 { 25000 } else { 100000 };
    fn new() -> Self {
        assert!(M == 30208 || M == 120832);
        Self(vec![0; M * Self::B / 8])
    }
    #[inline(always)]
    fn get(&self, i: usize) -> u32 {
        let p = i * Self::B / 8;
        if Self::B == 16 {
            u16::from_le_bytes(self.0[p..p + 2].try_into().unwrap()) as u32
        } else {
            let [a, b, c] = self.0[p..p + 3].try_into().unwrap();
            (u32::from_le_bytes([a, b, c, 0]) >> ((i & 3) * 2)) & 0x3ffff
        }
    }
    #[inline(always)]
    fn put(&mut self, i: usize, v: u32) {
        let p = i * Self::B / 8;
        if Self::B == 16 {
            self.0[p..p + 2].copy_from_slice(&(v as u16).to_le_bytes());
        } else {
            let [a, b, c] = self.0[p..p + 3].try_into().unwrap();
            let shift = (i & 3) * 2;
            let x = u32::from_le_bytes([a, b, c, 0]) & !(0x3ffff << shift);
            self.0[p..p + 3].copy_from_slice(&(x | v << shift).to_le_bytes()[..3]);
        }
    }
    #[inline(always)]
    fn code(i: usize, h: u32) -> u32 {
        (i + 1) as u32 | (h & 1) << (Self::B - 1)
    }
    #[inline(always)]
    fn id(rows: &[Hot], code: u32) -> u32 {
        rows[(code & Self::MASK) as usize - 1].id
    }
    fn swap(&mut self, i: usize, j: usize) {
        let a = self.get(i);
        let b = self.get(j);
        self.put(i, b);
        self.put(j, a)
    }
    fn reverse(&mut self, base: usize, n: usize) {
        for i in 0..n / 2 {
            self.swap(base + i, base + n - 1 - i)
        }
    }

    // Comparisons use both full IDs. Carry the winner's displacement to the next step.
    #[inline(always)]
    fn insert(
        &mut self,
        rows: &[Hot],
        slot: usize,
        mut id: u32,
        work: &mut Work,
        cap: u64,
    ) -> Result<(), Denied> {
        let h = hash(id);
        let mut p = home::<M>(h);
        let mut distance = 0;
        let mut code = Self::code(slot, h);
        loop {
            if work.probes >= cap {
                return Err(Denied::Cost);
            }
            work.probes += 1;
            let other = self.get(p);
            if other == 0 {
                self.put(p, code);
                return Ok(());
            }
            let old = Self::id(rows, other);
            let old_home = home::<M>(hash(old));
            let old_distance = if p < old_home {
                p + M - old_home
            } else {
                p - old_home
            };
            if distance > old_distance || (distance == old_distance && id < old) {
                self.put(p, code);
                work.moves += 1;
                distance = old_distance;
                code = other;
                id = old;
            }
            distance += 1;
            p = if p + 1 == M { 0 } else { p + 1 };
        }
    }
    #[inline(never)]
    fn scalar(&mut self, rows: &[Hot], cap: u64) -> Result<Work, Denied> {
        self.0.fill(0);
        self.scalar_continue(rows, cap, 0, Work::default())
    }
    #[inline(never)]
    fn scalar_continue(
        &mut self,
        rows: &[Hot],
        cap: u64,
        cut: usize,
        mut work: Work,
    ) -> Result<Work, Denied> {
        for (slot, row) in rows.iter().enumerate().skip(cut) {
            if row.id != 0 {
                self.insert(rows, slot, row.id, &mut work, cap)?
            }
        }
        Ok(work)
    }
    fn by_id(&mut self, rows: &[Hot], order: &mut [u64], cap: u64) -> Result<Work, Denied> {
        let mut work = Work::default();
        self.0.fill(0);
        let mut n = 0;
        for (slot, row) in rows.iter().enumerate() {
            if row.id != 0 {
                order[n] = (row.id as u64) << 32 | slot as u64;
                n += 1
            }
        }
        order[..n].sort_unstable();
        for &word in &order[..n] {
            self.insert(
                rows,
                word as u32 as usize,
                (word >> 32) as u32,
                &mut work,
                cap,
            )?
        }
        Ok(work)
    }
    fn sift(&mut self, rows: &[Hot], base: usize, mut i: usize, n: usize) {
        let entry = |t: &Self, i: usize| {
            let slot = t.get(base + i);
            let id = Self::id(rows, slot);
            ((home::<M>(hash(id)), id), slot)
        };
        while 2 * i + 1 < n {
            let cur = entry(self, i);
            let mut j = 2 * i + 1;
            let mut best = entry(self, j);
            if j + 1 < n {
                let other = entry(self, j + 1);
                if other.0 > best.0 {
                    best = other;
                    j += 1
                }
            }
            if cur.0 >= best.0 {
                break;
            }
            self.put(base + i, best.1);
            self.put(base + j, cur.1);
            i = j;
        }
    }
    fn heap(&mut self, rows: &[Hot], n: usize, cap: u64) -> Result<Work, Denied> {
        let base = M - n;
        let mut dst = base;
        for (slot, row) in rows.iter().enumerate() {
            if row.id != 0 {
                self.put(dst, (slot + 1) as u32);
                dst += 1
            }
        }
        assert_eq!(dst, M);
        for i in (0..n / 2).rev() {
            self.sift(rows, base, i, n)
        }
        for i in (1..n).rev() {
            self.swap(base, base + i);
            self.sift(rows, base, 0, i)
        }
        let mut end = 0;
        for i in base..M {
            end = end.max(home::<M>(hash(Self::id(rows, self.get(i))))) + 1
        }
        let c = end.saturating_sub(M);
        self.scatter(
            rows,
            base,
            c,
            cap,
            Work {
                c,
                route: "heap",
                ..Work::default()
            },
        )
    }
    fn scatter(
        &mut self,
        rows: &[Hot],
        base: usize,
        c: usize,
        cap: u64,
        mut work: Work,
    ) -> Result<Work, Denied> {
        let mut y = c;
        for i in base..M {
            let slot = self.get(i);
            let h = hash(Self::id(rows, slot));
            let b = home::<M>(h);
            while y < b {
                self.put(y - c, 0);
                y += 1
            }
            work.probes += (y - b + 1) as u64;
            debug_assert!(y - c <= i);
            self.put(y - c, Self::code(slot as usize - 1, h));
            y += 1;
        }
        for i in y - c..M {
            self.put(i, 0)
        }
        if c != 0 {
            self.reverse(0, M);
            self.reverse(0, c);
            self.reverse(c, M - c);
        }
        if work.probes > cap {
            Err(Denied::Cost)
        } else {
            Ok(work)
        }
    }
    #[inline(always)]
    fn looks_sequential(rows: &[Hot], live_count: usize) -> bool {
        let len = live_count.min(rows.len());
        if len < 32 {
            return false;
        }
        let base = rows[0].id;
        if base == 0 {
            return false;
        }
        // 16-point strided sample + adjacent step check strictly within `0..live_count`
        // (eliminates both the starter-NPC trap and the 50%-population trap).
        let stride = len / 16;
        for k in 0..16 {
            let idx = k * stride;
            let expected = base.wrapping_add(idx as u32);
            if rows[idx].id != expected || rows[idx + 1].id != expected.wrapping_add(1) {
                return false;
            }
        }
        rows[len - 1].id == base.wrapping_add((len - 1) as u32)
    }

    /// Branchless `16 x 18-bit = 36 B` (`4 x u64 + 1 x u32`) aligned word-merging packer
    /// matching D24 `CompactReverseMap` v2 (`BUG-WS-P0-13`).
    #[inline(always)]
    fn pack_16x18b_aligned(dst: &mut [u8; 36], vals: &[u32; 16]) {
        let m = 0x3_ffffu64;
        let v = |i: usize| (vals[i] as u64) & m;
        // 4 x u64 = 256 bits + 1 x u32 = 32 bits => 288 bits = 16 x 18 bits exact.
        let w0 = v(0) | (v(1) << 18) | (v(2) << 36) | (v(3) << 54);
        let w1 = (v(3) >> 10) | (v(4) << 8) | (v(5) << 26) | (v(6) << 44) | (v(7) << 62);
        let w2 = (v(7) >> 2) | (v(8) << 16) | (v(9) << 34) | (v(10) << 52);
        let w3 = (v(10) >> 12) | (v(11) << 6) | (v(12) << 24) | (v(13) << 42) | (v(14) << 60);
        let w4 = ((v(14) >> 4) | (v(15) << 14)) as u32;
        dst[0..8].copy_from_slice(&w0.to_le_bytes());
        dst[8..16].copy_from_slice(&w1.to_le_bytes());
        dst[16..24].copy_from_slice(&w2.to_le_bytes());
        dst[24..32].copy_from_slice(&w3.to_le_bytes());
        dst[32..36].copy_from_slice(&w4.to_le_bytes());
    }

    // Consecutive pairs and triples cover 4..=8 bytes. Merge overlapping end words
    // before storing so both writes agree on the overlap and preserve outside neighbors.
    #[inline(always)]
    fn insert_tie<const LEN: usize>(&mut self, rows: &[Hot], p: usize) -> u64 {
        debug_assert!((LEN == 2 || LEN == 3) && p + LEN <= M);
        if Self::B == 16 && LEN == 2 {
            let raw = u32::from_le_bytes(self.0[p * 2..p * 2 + 4].try_into().unwrap());
            let a = raw & 0xffff;
            let b = raw >> 16;
            let flip = Self::id(rows, a) > Self::id(rows, b);
            let pair = raw.rotate_left(16 * flip as u32);
            self.0[p * 2..p * 2 + 4].copy_from_slice(&pair.to_le_bytes());
            return flip as u64;
        }
        let start = p * Self::B / 8;
        let shift = (p * Self::B) & 7;
        let end = (shift + LEN * Self::B).div_ceil(8) - 4;
        let bytes = &mut self.0[start..start + end + 4];
        let lo = u32::from_le_bytes(bytes[..4].try_into().unwrap());
        let hi = u32::from_le_bytes(bytes[end..].try_into().unwrap());
        let raw = lo as u64 | ((hi as u64) << (end * 8));
        let codes = raw >> shift;
        let a = codes as u32;
        let b = (codes >> Self::B) as u32;
        let mask = (1u32 << Self::B) - 1;
        let moves;
        let out;
        if LEN == 2 {
            let flip = Self::id(rows, a) > Self::id(rows, b);
            moves = flip as u64;
            let delta = if flip { (a ^ b) & mask } else { 0 } as u64;
            out = raw ^ ((delta | (delta << Self::B)) << shift);
        } else {
            let c = (codes >> (2 * Self::B)) as u32;
            let id = Self::id(rows, c);
            let first = Self::id(rows, a) > id;
            let second = Self::id(rows, b) > id;
            moves = first as u64 + second as u64;
            let x = if first { c } else { a };
            let y = if first {
                a
            } else if second {
                c
            } else {
                b
            };
            let z = if second { b } else { c };
            let sorted = ((x & mask) as u64)
                | (((y & mask) as u64) << Self::B)
                | (((z & mask) as u64) << (2 * Self::B));
            let bits = ((1u64 << (3 * Self::B)) - 1) << shift;
            out = (raw & !bits) | (sorted << shift);
        }
        bytes[..4].copy_from_slice(&(out as u32).to_le_bytes());
        bytes[end..].copy_from_slice(&((out >> (end * 8)) as u32).to_le_bytes());
        moves
    }

    #[inline(always)]
    fn scatter_one(&mut self, cursors: &mut [u16], b: usize, slot: usize, h: u32) {
        let cursor = cursors[b];
        cursors[b] = cursor.wrapping_add(4097);
        let place = b + ((cursor & 4095) as usize);
        let p = if place < M { place } else { place - M };
        let code = Self::code(slot, h);
        if Self::B == 16 {
            self.0[2 * p..2 * p + 2].copy_from_slice(&(code as u16).to_le_bytes());
        } else if p + 1 < M {
            let start = p * 18 / 8;
            let bytes = &mut self.0[start..start + 4];
            let w = u32::from_le_bytes((&*bytes).try_into().unwrap());
            let v = code << ((p & 3) * 2);
            bytes.copy_from_slice(&(w | v).to_le_bytes());
        } else {
            self.put(p, code);
        }
    }

    #[inline(always)]
    fn scatter_branchless(&mut self, cursors: &mut [u16], b: usize, slot: usize, h: u32, live: bool) {
        let keep = live as u16;
        let cursor = cursors[b];
        cursors[b] = cursor.wrapping_add(4097 * keep);
        let place = b + ((cursor & 4095) as usize);
        let p = if place < M { place } else { place - M };
        let code = if live { Self::code(slot, h) } else { 0 };
        if Self::B == 16 {
            let bytes = &mut self.0[2 * p..2 * p + 2];
            let w = u16::from_le_bytes((&*bytes).try_into().unwrap());
            bytes.copy_from_slice(&(w | (code as u16)).to_le_bytes());
        } else if p + 1 < M {
            let start = p * 18 / 8;
            let bytes = &mut self.0[start..start + 4];
            let w = u32::from_le_bytes((&*bytes).try_into().unwrap());
            let v = code << ((p & 3) * 2);
            bytes.copy_from_slice(&(w | v).to_le_bytes());
        } else if live {
            self.put(p, code);
        }
    }

    fn adaptive<const TRACE: bool>(
        &mut self,
        rows: &[Hot],
        n: usize,
        cursors: &mut [u16],
        flags: &mut [u64],
        cap: u64,
        phase: &mut Phases,
    ) -> Result<Work, Denied> {
        let trial = cap.min(16 * n as u64);
        // Strided sequential fast path over `0..n` (fixes 50%-population & starter-NPC traps).
        if Self::looks_sequential(rows, n) {
            let seq_trial = cap.min(4 * n as u64);
            return match self.scalar(rows, seq_trial) {
                Err(Denied::Cost) if seq_trial < cap => {
                    self.fast::<TRACE>(rows, n, cursors, flags, cap, phase)
                }
                result => result,
            };
        }
        // Collision probe for every other `n >= 256`:
        // - `n < 30% * CAP`: 256 homes, 64 repeats allowed. A few repeats are normal at low load,
        //   where direct insertion is cheapest. A colliding world still stops within 256 probes.
        // - `n >= 30% * CAP`: `CAP / 32` homes (`781` ML / `3,125` DA), no repeat allowed.
        let mut prefix_probes = 0u64;
        if n >= 256 {
            let low = n * 10 < 3 * Self::CAP;
            let probe_limit = if low { 256u64 } else { (Self::CAP / 32) as u64 };
            let allowed = if low { 64u32 } else { 0 };
            let mut repeats = 0u32;
            flags.fill(0);
            for row in rows {
                if row.id == 0 {
                    continue;
                }
                if prefix_probes >= cap {
                    return Err(Denied::Cost);
                }
                prefix_probes += 1;
                let b = home::<M>(hash(row.id));
                let word = &mut flags[b >> 6];
                let bit = 1u64 << (b & 63);
                repeats += u32::from(*word & bit != 0);
                if repeats > allowed {
                    if TRACE {
                        phase.split(0);
                    }
                    let mut result = self.fast::<TRACE>(rows, n, cursors, flags, cap, phase)?;
                    result.prefix = prefix_probes;
                    return Ok(result);
                }
                *word |= bit;
                if prefix_probes == probe_limit {
                    break;
                }
            }
        }
        let mut result = match self.scalar(rows, trial) {
            Err(Denied::Cost) if trial < cap => self.radix(rows, n, cap),
            result => result,
        }?;
        result.prefix = prefix_probes;
        Ok(result)
    }

    fn staged_radix(&mut self, ids: &[u32], n: usize, stage: &mut [Hot], cap: u64) -> Result<Work, Denied> {
        for (row, &id) in stage.iter_mut().zip(ids) {
            *row = Hot { other: [0; 12], id };
        }
        self.radix(&stage[..ids.len()], n, cap)
    }

    /// Columnar `CitizenHotSoA.ids: &[u32]` tropical-monoid rebuild. It reads 4 B a row, not 16 B.
    /// Bit-identical (`memcmp == 0`) to `scalar()` / `fast()` across all inputs. Each heavy
    /// fallback copies the IDs into the caller's reserved `stage` for the row-based radix.
    fn fast_soa(
        &mut self,
        ids: &[u32],
        n: usize,
        cursors: &mut [u16],
        flags: &mut [u64],
        stage: &mut [Hot],
        cap: u64,
    ) -> Result<Work, Denied> {
        cursors.fill(0);
        let full = n == ids.len();
        if full {
            let mut i = 0;
            while i + 4 <= ids.len() {
                let b0 = home::<M>(hash(ids[i]));
                let b1 = home::<M>(hash(ids[i + 1]));
                let b2 = home::<M>(hash(ids[i + 2]));
                let b3 = home::<M>(hash(ids[i + 3]));
                cursors[b0] = cursors[b0].saturating_add(1);
                cursors[b1] = cursors[b1].saturating_add(1);
                cursors[b2] = cursors[b2].saturating_add(1);
                cursors[b3] = cursors[b3].saturating_add(1);
                i += 4;
            }
            while i < ids.len() {
                let b = home::<M>(hash(ids[i]));
                cursors[b] = cursors[b].saturating_add(1);
                i += 1;
            }
        } else {
            for &id in ids {
                if id != 0 {
                    let b = home::<M>(hash(id));
                    cursors[b] = cursors[b].saturating_add(1);
                }
            }
        }

        let stride = M / 4;
        let words = stride / 64;
        let (c01, c23) = cursors.split_at_mut(2 * stride);
        let (c0, c1) = c01.split_at_mut(stride);
        let (c2, c3) = c23.split_at_mut(stride);
        let (f01, f23) = flags.split_at_mut(2 * words);
        let (f0, f1) = f01.split_at_mut(words);
        let (f2, f3) = f23.split_at_mut(words);

        let (mut q0, mut q1, mut q2, mut q3) = (0usize, 0usize, 0usize, 0usize);
        let (mut t0, mut t1, mut t2, mut t3) = (0usize, 0usize, 0usize, 0usize);
        let (mut s0, mut s1, mut s2, mut s3) = (0u64, 0u64, 0u64, 0u64);
        let mut peak_bits = 0usize;
        let mut heavy_bits = 0usize;

        for block in 0..words {
            let base = block * 64;
            let (mut m0, mut m1, mut m2, mut m3) = (0u64, 0u64, 0u64, 0u64);
            let s_c0 = &mut c0[base..base + 64];
            let s_c1 = &mut c1[base..base + 64];
            let s_c2 = &mut c2[base..base + 64];
            let s_c3 = &mut c3[base..base + 64];
            for i in 0..64 {
                let a0 = s_c0[i] as usize;
                let a1 = s_c1[i] as usize;
                let a2 = s_c2[i] as usize;
                let a3 = s_c3[i] as usize;
                heavy_bits |= a0.saturating_sub(1)
                    | a1.saturating_sub(1)
                    | a2.saturating_sub(1)
                    | a3.saturating_sub(1);
                t0 += a0;
                t1 += a1;
                t2 += a2;
                t3 += a3;
                m0 |= ((a0 > 1) as u64) << i;
                m1 |= ((a1 > 1) as u64) << i;
                m2 |= ((a2 > 1) as u64) << i;
                m3 |= ((a3 > 1) as u64) << i;
                s_c0[i] = q0 as u16 | (((a0 == 0) as u16) << 15);
                s_c1[i] = q1 as u16 | (((a1 == 0) as u16) << 15);
                s_c2[i] = q2 as u16 | (((a2 == 0) as u16) << 15);
                s_c3[i] = q3 as u16 | (((a3 == 0) as u16) << 15);
                s0 += q0 as u64;
                s1 += q1 as u64;
                s2 += q2 as u64;
                s3 += q3 as u64;
                q0 = (q0 + a0).saturating_sub(1);
                q1 = (q1 + a1).saturating_sub(1);
                q2 = (q2 + a2).saturating_sub(1);
                q3 = (q3 + a3).saturating_sub(1);
                peak_bits |= q0 | q1 | q2 | q3;
            }
            f0[block] = m0;
            f1[block] = m1;
            f2[block] = m2;
            f3[block] = m3;
        }
        if heavy_bits >= 16 || peak_bits >= 4096 {
            return self.staged_radix(ids, n, stage, cap);
        }

        let backlog = [q0, q1, q2, q3];
        let totals = [t0, t1, t2, t3];
        let mut sum = n as u64 + s0 + s1 + s2 + s3;
        let mut c = 0usize;
        for j in 0..4 {
            c = backlog[j].max((c + totals[j]).saturating_sub(stride));
        }
        let mut incoming = c;
        for j in 0..4 {
            let mut q = incoming;
            if q >= 4096 {
                return self.staged_radix(ids, n, stage, cap);
            }
            incoming = backlog[j].max((q + totals[j]).saturating_sub(stride));
            let lane = &mut cursors[j * stride..(j + 1) * stride];
            for i in 0..stride {
                let old = lane[i] as usize;
                let old_q = old & 4095;
                if q == old_q {
                    break;
                }
                let next = if i + 1 < stride {
                    (lane[i + 1] & 4095) as usize
                } else {
                    backlog[j]
                };
                let a = if old >= 32768 { 0 } else { next + 1 - old_q };
                sum += (q - old_q) as u64;
                lane[i] = q as u16;
                q = (q + a).saturating_sub(1);
                if q >= 4096 {
                    return self.staged_radix(ids, n, stage, cap);
                }
            }
        }
        let mut work = Work {
            c,
            probes: sum,
            route: "cursor_soa",
            ..Work::default()
        };
        if work.probes > cap {
            return Err(Denied::Cost);
        }

        self.0.fill(0);
        for (slot, &id) in ids.iter().enumerate() {
            if id != 0 {
                let h = hash(id);
                let b = home::<M>(h);
                self.scatter_one(cursors, b, slot, h);
            }
        }
        let id_of = |code: u32| -> u32 { ids[(code & Self::MASK) as usize - 1] };
        for (block, &bits) in flags.iter().enumerate() {
            let mut m = bits;
            while m != 0 {
                let b = block * 64 + m.trailing_zeros() as usize;
                m &= m - 1;
                let cursor = cursors[b].wrapping_sub(1);
                let len = 1 + ((cursor.wrapping_sub(4096) >> 12) as usize);
                let end = b + ((cursor & 4095) as usize) + 1;
                let begin = end - len;
                let p = if begin < M { begin } else { begin - M };
                for i in 1..len {
                    let mut w = if p + i < M { p + i } else { p + i - M };
                    let item = self.get(w);
                    let id = id_of(item);
                    for _ in 0..i {
                        let prev = if w == 0 { M - 1 } else { w - 1 };
                        let v = self.get(prev);
                        if id_of(v) < id {
                            break;
                        }
                        self.put(w, v);
                        w = prev;
                        work.moves += 1;
                    }
                    self.put(w, item);
                }
            }
        }
        Ok(work)
    }

    // Single-threaded 4-quarter lockstep tropical-monoid cursor rebuild within exact
    // 2M + M/8 scratch reservation (cursors + flags only; zero extra buffers or allocations).
    fn fast<const TRACE: bool>(
        &mut self,
        rows: &[Hot],
        n: usize,
        cursors: &mut [u16],
        flags: &mut [u64],
        cap: u64,
        phase: &mut Phases,
    ) -> Result<Work, Denied> {
        cursors.fill(0);
        let full = n == rows.len();
        if full {
            let mut i = 0;
            while i + 4 <= rows.len() {
                let b0 = home::<M>(hash(rows[i].id));
                let b1 = home::<M>(hash(rows[i + 1].id));
                let b2 = home::<M>(hash(rows[i + 2].id));
                let b3 = home::<M>(hash(rows[i + 3].id));
                cursors[b0] = cursors[b0].saturating_add(1);
                cursors[b1] = cursors[b1].saturating_add(1);
                cursors[b2] = cursors[b2].saturating_add(1);
                cursors[b3] = cursors[b3].saturating_add(1);
                i += 4;
            }
            while i < rows.len() {
                let b = home::<M>(hash(rows[i].id));
                cursors[b] = cursors[b].saturating_add(1);
                i += 1;
            }
        } else {
            let mut i = 0;
            while i + 4 <= rows.len() {
                let id0 = rows[i].id;
                let id1 = rows[i + 1].id;
                let id2 = rows[i + 2].id;
                let id3 = rows[i + 3].id;
                let b0 = home::<M>(hash(id0));
                let b1 = home::<M>(hash(id1));
                let b2 = home::<M>(hash(id2));
                let b3 = home::<M>(hash(id3));
                cursors[b0] = cursors[b0].saturating_add((id0 != 0) as u16);
                cursors[b1] = cursors[b1].saturating_add((id1 != 0) as u16);
                cursors[b2] = cursors[b2].saturating_add((id2 != 0) as u16);
                cursors[b3] = cursors[b3].saturating_add((id3 != 0) as u16);
                i += 4;
            }
            while i < rows.len() {
                let id = rows[i].id;
                let b = home::<M>(hash(id));
                cursors[b] = cursors[b].saturating_add((id != 0) as u16);
                i += 1;
            }
        }
        if TRACE {
            phase.split(1);
        }

        // Four independent zero-start queues processed in lockstep on one thread.
        // Both M=30208 and M=120832 are multiples of 256 (stride = M / 4 is multiple of 64).
        let stride = M / 4;
        let words = stride / 64;
        let (c01, c23) = cursors.split_at_mut(2 * stride);
        let (c0, c1) = c01.split_at_mut(stride);
        let (c2, c3) = c23.split_at_mut(stride);
        let (f01, f23) = flags.split_at_mut(2 * words);
        let (f0, f1) = f01.split_at_mut(words);
        let (f2, f3) = f23.split_at_mut(words);

        let (mut q0, mut q1, mut q2, mut q3) = (0usize, 0usize, 0usize, 0usize);
        let (mut t0, mut t1, mut t2, mut t3) = (0usize, 0usize, 0usize, 0usize);
        let (mut s0, mut s1, mut s2, mut s3) = (0u64, 0u64, 0u64, 0u64);
        let mut peak_bits = 0usize;
        let mut heavy_bits = 0usize;

        for block in 0..words {
            let base = block * 64;
            let (mut m0, mut m1, mut m2, mut m3) = (0u64, 0u64, 0u64, 0u64);
            let s_c0 = &mut c0[base..base + 64];
            let s_c1 = &mut c1[base..base + 64];
            let s_c2 = &mut c2[base..base + 64];
            let s_c3 = &mut c3[base..base + 64];
            for i in 0..64 {
                let a0 = s_c0[i] as usize;
                let a1 = s_c1[i] as usize;
                let a2 = s_c2[i] as usize;
                let a3 = s_c3[i] as usize;
                heavy_bits |= a0.saturating_sub(1)
                    | a1.saturating_sub(1)
                    | a2.saturating_sub(1)
                    | a3.saturating_sub(1);
                t0 += a0;
                t1 += a1;
                t2 += a2;
                t3 += a3;
                m0 |= ((a0 > 1) as u64) << i;
                m1 |= ((a1 > 1) as u64) << i;
                m2 |= ((a2 > 1) as u64) << i;
                m3 |= ((a3 > 1) as u64) << i;
                s_c0[i] = q0 as u16 | (((a0 == 0) as u16) << 15);
                s_c1[i] = q1 as u16 | (((a1 == 0) as u16) << 15);
                s_c2[i] = q2 as u16 | (((a2 == 0) as u16) << 15);
                s_c3[i] = q3 as u16 | (((a3 == 0) as u16) << 15);
                s0 += q0 as u64;
                s1 += q1 as u64;
                s2 += q2 as u64;
                s3 += q3 as u64;
                q0 = (q0 + a0).saturating_sub(1);
                q1 = (q1 + a1).saturating_sub(1);
                q2 = (q2 + a2).saturating_sub(1);
                q3 = (q3 + a3).saturating_sub(1);
                peak_bits |= q0 | q1 | q2 | q3;
            }
            f0[block] = m0;
            f1[block] = m1;
            f2[block] = m2;
            f3[block] = m3;
        }
        if heavy_bits >= 16 || peak_bits >= 4096 {
            return self.radix(rows, n, cap);
        }

        let backlog = [q0, q1, q2, q3];
        let totals = [t0, t1, t2, t3];
        let mut sum = n as u64 + s0 + s1 + s2 + s3;
        // Compose tropical affine maps F_j(b) = max(backlog[j], b + totals[j] - stride)
        // from zero to find the unique cyclic fixed point c, then repair each quarter prefix.
        let mut c = 0usize;
        for j in 0..4 {
            c = backlog[j].max((c + totals[j]).saturating_sub(stride));
        }
        let mut incoming = c;
        for j in 0..4 {
            let mut q = incoming;
            if q >= 4096 {
                return self.radix(rows, n, cap);
            }
            incoming = backlog[j].max((q + totals[j]).saturating_sub(stride));
            let lane = &mut cursors[j * stride..(j + 1) * stride];
            for i in 0..stride {
                let old = lane[i] as usize;
                let old_q = old & 4095;
                if q == old_q {
                    break;
                }
                let next = if i + 1 < stride {
                    (lane[i + 1] & 4095) as usize
                } else {
                    backlog[j]
                };
                let a = if old >= 32768 { 0 } else { next + 1 - old_q };
                sum += (q - old_q) as u64;
                lane[i] = q as u16;
                q = (q + a).saturating_sub(1);
                if q >= 4096 {
                    return self.radix(rows, n, cap);
                }
            }
        }
        if TRACE {
            phase.split(2);
        }
        let mut work = Work {
            c,
            probes: sum,
            route: "cursor",
            ..Work::default()
        };
        if work.probes > cap {
            return Err(Denied::Cost);
        }

        self.0.fill(0);
        if full {
            let mut slot = 0usize;
            while slot + 4 <= rows.len() {
                let h0 = hash(rows[slot].id);
                let h1 = hash(rows[slot + 1].id);
                let h2 = hash(rows[slot + 2].id);
                let h3 = hash(rows[slot + 3].id);
                let b0 = home::<M>(h0);
                let b1 = home::<M>(h1);
                let b2 = home::<M>(h2);
                let b3 = home::<M>(h3);
                self.scatter_one(cursors, b0, slot, h0);
                self.scatter_one(cursors, b1, slot + 1, h1);
                self.scatter_one(cursors, b2, slot + 2, h2);
                self.scatter_one(cursors, b3, slot + 3, h3);
                slot += 4;
            }
            while slot < rows.len() {
                let h = hash(rows[slot].id);
                let b = home::<M>(h);
                self.scatter_one(cursors, b, slot, h);
                slot += 1;
            }
        } else {
            let mut slot = 0usize;
            while slot + 4 <= rows.len() {
                let id0 = rows[slot].id;
                let id1 = rows[slot + 1].id;
                let id2 = rows[slot + 2].id;
                let id3 = rows[slot + 3].id;
                let h0 = hash(id0);
                let h1 = hash(id1);
                let h2 = hash(id2);
                let h3 = hash(id3);
                let b0 = home::<M>(h0);
                let b1 = home::<M>(h1);
                let b2 = home::<M>(h2);
                let b3 = home::<M>(h3);
                self.scatter_branchless(cursors, b0, slot, h0, id0 != 0);
                self.scatter_branchless(cursors, b1, slot + 1, h1, id1 != 0);
                self.scatter_branchless(cursors, b2, slot + 2, h2, id2 != 0);
                self.scatter_branchless(cursors, b3, slot + 3, h3, id3 != 0);
                slot += 4;
            }
            while slot < rows.len() {
                let id = rows[slot].id;
                let h = hash(id);
                let b = home::<M>(h);
                self.scatter_branchless(cursors, b, slot, h, id != 0);
                slot += 1;
            }
        }

        // All slots in a tie are contiguous cyclically. Sort pairs first, then
        // resolve groups with >= 3 entries using insert_tie::<3> + tail insertion.
        for (block, &bits) in flags.iter().enumerate() {
            let mut m = bits;
            let mut more = 0u64;
            while m != 0 {
                let b = block * 64 + m.trailing_zeros() as usize;
                m &= m - 1;
                let cursor = cursors[b].wrapping_sub(1);
                let len = 1 + ((cursor.wrapping_sub(4096) >> 12) as usize);
                let end = b + ((cursor & 4095) as usize) + 1;
                let begin = end - len;
                let p = if begin < M { begin } else { begin - M };
                if p + 1 < M {
                    work.moves += self.insert_tie::<2>(rows, p);
                } else {
                    let a = self.get(p);
                    let v = self.get(0);
                    if Self::id(rows, a) > Self::id(rows, v) {
                        self.put(p, v);
                        self.put(0, a);
                        work.moves += 1;
                    }
                }
                more |= ((len > 2) as u64) << (b & 63);
            }
            while more != 0 {
                let b = block * 64 + more.trailing_zeros() as usize;
                more &= more - 1;
                let cursor = cursors[b].wrapping_sub(1);
                let len = 1 + ((cursor.wrapping_sub(4096) >> 12) as usize);
                let end = b + ((cursor & 4095) as usize) + 1;
                let begin = end - len;
                let p = if begin < M { begin } else { begin - M };
                let sorted = if p + 2 < M {
                    work.moves += self.insert_tie::<3>(rows, p);
                    3
                } else {
                    2
                };
                for i in sorted..len {
                    let mut w = if p + i < M { p + i } else { p + i - M };
                    let item = self.get(w);
                    let id = Self::id(rows, item);
                    for _ in 0..i {
                        let prev = if w == 0 { M - 1 } else { w - 1 };
                        let v = self.get(prev);
                        if Self::id(rows, v) < id {
                            break;
                        }
                        self.put(w, v);
                        w = prev;
                        work.moves += 1;
                    }
                    self.put(w, item);
                }
            }
        }
        if TRACE {
            phase.split(3);
        }
        Ok(work)
    }
}
#[derive(Debug, Default, Clone, Copy)]
struct Work {
    probes: u64,
    moves: u64,
    c: usize,
    route: &'static str,
    prefix: u64,
}
struct Phases {
    last: Instant,
    t: [u64; 4],
}
impl Phases {
    fn new() -> Self {
        Self {
            last: Instant::now(),
            t: [0; 4],
        }
    }
    fn split(&mut self, i: usize) {
        let now = Instant::now();
        self.t[i] = (now - self.last).as_nanos() as u64;
        self.last = now;
    }
}
#[derive(Debug, PartialEq)]
enum Denied {
    Cost,
    Resources,
}

// The private builder accepts a fenced, validated owner image only. This
// example reserves each worst-case resource before even the scalar prefix.
const SEQUENTIAL_READS: u64 = 34; // looks_sequential: first ID, 16 pairs, last ID
#[derive(Debug, Clone, Copy)]
struct Reservation {
    packed_reads: u64,
    owner_reads: u64,
    packed_writes: u64,
    cursor_accesses: u64,
    prefix_accesses: u64,
    scratch_bytes: u64,
}
impl Reservation {
    fn adaptive<const M: usize>(n: usize, cap: u64) -> Self {
        let c = Table::<M>::CAP as u64;
        let m = M as u64;
        let n = n as u64;
        let cap = cap.min(16 * n);
        let digits = m + 4 * 256 * (n / 17);
        // Counting and branchless scatter also visit the cursor and bucket of a vacant row.
        let vacant = c - n;
        Self {
            packed_reads: cap + 22 * n + 2 * m + 3 * vacant,
            owner_reads: SEQUENTIAL_READS + c + cap + c + 2 * c + 22 * n,
            packed_writes: m + cap + 15 * n + 3 * m + 3 * vacant,
            // The last two terms are the selector's flag clear and its one-bit tests and sets.
            cursor_accesses: 6 * m
                + 6 * n
                + 4 * vacant
                + m / 32
                + m / 64
                + 2 * (c / 32).max(256),
            prefix_accesses: 4 * (m / 128) + 27 * n + 3 * m + 6 * digits,
            scratch_bytes: 2 * m + m / 8,
        }
    }
    /// The columnar entry adds one `Hot` staging row per owner slot for its radix fallback.
    fn columnar<const M: usize>(n: usize, cap: u64) -> Self {
        let mut all = Self::adaptive::<M>(n, cap);
        all.scratch_bytes += (Table::<M>::CAP * size_of::<Hot>()) as u64;
        all
    }
    fn fits(&self, available: Self) -> bool {
        self.packed_reads <= available.packed_reads
            && self.owner_reads <= available.owner_reads
            && self.packed_writes <= available.packed_writes
            && self.cursor_accesses <= available.cursor_accesses
            && self.prefix_accesses <= available.prefix_accesses
            && self.scratch_bytes <= available.scratch_bytes
    }
}

struct Bench<const M: usize> {
    table: Table<M>,
    cursors: Vec<u16>,
    flags: Vec<u64>,
    order: Vec<u64>,
    stage: Vec<Hot>,
}
impl<const M: usize> Bench<M> {
    fn new() -> Self {
        Self {
            table: Table::new(),
            cursors: vec![0; M],
            flags: vec![0; M / 64],
            order: vec![0; Table::<M>::CAP],
            stage: vec![Hot::default(); Table::<M>::CAP],
        }
    }
    fn columnar(
        &mut self,
        ids: &[u32],
        n: usize,
        cap: u64,
        available: Reservation,
    ) -> Result<Work, Denied> {
        if ids.len() != Table::<M>::CAP
            || n > ids.len()
            || cap > (Table::<M>::CAP as u64).pow(2)
            || !Reservation::columnar::<M>(n, cap).fits(available)
        {
            return Err(Denied::Resources);
        }
        self.table.fast_soa(
            ids,
            n,
            &mut self.cursors,
            &mut self.flags,
            &mut self.stage,
            cap,
        )
    }
    fn candidate<const TRACE: bool>(
        &mut self,
        rows: &[Hot],
        n: usize,
        cap: u64,
        available: Reservation,
        phase: &mut Phases,
    ) -> Result<Work, Denied> {
        if rows.len() != Table::<M>::CAP
            || n > rows.len()
            || self.cursors.len() != M
            || self.flags.len() != M / 64
            || cap > (Table::<M>::CAP as u64).pow(2)
            || !Reservation::adaptive::<M>(n, cap).fits(available)
        {
            return Err(Denied::Resources);
        }
        self.table.adaptive::<TRACE>(
            rows,
            n,
            &mut self.cursors,
            &mut self.flags,
            cap,
            phase,
        )
    }
}

// All generation, validation, comparison, logging and oracle storage live
// outside the measured kernels. A nonzero xorshift32 state cycles without repeats.
struct Rng(u32);
impl Rng {
    fn next(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }
    fn shuffle<T>(&mut self, a: &mut [T]) {
        for i in (1..a.len()).rev() {
            a.swap(i, self.next() as usize % (i + 1))
        }
    }
}

fn inverse(h: u32) -> u32 {
    (h ^ (h >> 16)).wrapping_mul(0x144cbc89)
}
fn lower<const M: usize>(b: usize) -> u64 {
    ((b as u64) << 32).div_ceil(M as u64)
}
fn from_bucket<const M: usize>(b: usize, j: usize) -> u32 {
    let h = lower::<M>(b) + 1 + j as u64;
    assert!(h < lower::<M>(b + 1));
    let id = inverse(h as u32);
    assert!(id != 0 && id != u32::MAX);
    assert_eq!(home::<M>(hash(id)), b);
    id
}
const CASES: [&str; 8] = [
    "random",
    "ascending",
    "dense",
    "wrapped",
    "sequential",
    "injective",
    "half",
    "sparse",
];
fn fixture<const M: usize>(case: &str, seed: u32) -> (Vec<Hot>, usize) {
    let c = Table::<M>::CAP;
    let n = match case {
        "dense" => 19 * c / 20,
        "half" => c / 2,
        "sparse" => c / 16,
        _ => c,
    };
    let mut rng = Rng(seed);
    let mut rows = vec![Hot::default(); c];
    for (i, r) in rows[..n].iter_mut().enumerate() {
        r.id = match case {
            "sequential" => i as u32 + 1,
            "injective" => from_bucket::<M>(i * M / n, 1),
            "wrapped" => from_bucket::<M>(
                (M - 20 + (i / 40) * M / (n / 40) + i % 20) % M,
                (i % 40) / 20,
            ),
            "random" | "ascending" | "dense" | "half" | "sparse" => loop {
                let id = rng.next();
                if id != u32::MAX {
                    break id;
                }
            },
            _ => panic!("unknown case"),
        };
    }
    match case {
        "ascending" => rows.sort_unstable_by_key(|r| r.id),
        "injective" | "wrapped" | "dense" | "half" | "sparse" => rng.shuffle(&mut rows),
        _ => {}
    }
    let mut ids: Vec<_> = rows.iter().map(|r| r.id).filter(|&x| x != 0).collect();
    ids.sort_unstable();
    ids.dedup();
    assert!(ids.len() == n && ids.last() != Some(&u32::MAX));
    (rows, n)
}

// Unpack the reference again bit by bit. This checks H2 and binding coverage,
// verifies cyclic distances and counts actual crossings of the cut at zero.
fn audit<const M: usize>(t: &Table<M>, rows: &[Hot], work: Work) -> usize {
    let mut seen = vec![false; rows.len()];
    let mut p = 0u64;
    let mut wraps = 0;
    for i in 0..M {
        let mut code = 0;
        for j in 0..Table::<M>::B {
            let bit = Table::<M>::B * i + j;
            code |= (((t.0[bit / 8] >> (bit % 8)) & 1) as u32) << j;
        }
        if code == 0 {
            continue;
        }
        let slot = (code & Table::<M>::MASK) as usize - 1;
        assert!(!seen[slot] && rows[slot].id != 0);
        seen[slot] = true;
        let h = hash(rows[slot].id);
        assert_eq!(Table::<M>::code(slot, h), code);
        let b = home::<M>(h);
        p += ((M + i - b) % M + 1) as u64;
        wraps += (i < b) as usize;
    }
    for (s, row) in seen.iter().zip(rows) {
        assert_eq!(*s, row.id != 0)
    }
    assert_eq!(p, work.probes);
    wraps
}
fn pathological<const M: usize>(time: bool) {
    let c = Table::<M>::CAP;
    let mut rows = Vec::new();
    let mut expect = Table::<M>::new();
    let first = M - if M == 30208 { 1 } else { 6 };
    let mut p = 0u64;
    for b in first..M {
        let mut keys: Vec<u32> = (lower::<M>(b)..lower::<M>(b + 1))
            .filter(|h| M != 30208 || h & 1 == 0)
            .map(|h| inverse(h as u32))
            .filter(|&id| id >= 1 << 31 && id != u32::MAX)
            .collect();
        keys.sort_unstable();
        for id in keys.into_iter().take(c - rows.len()) {
            let dest = first + rows.len();
            p += (dest + 1 - b) as u64;
            expect.put(dest % M, Table::<M>::code(rows.len(), hash(id)));
            rows.push(Hot { other: [0; 12], id });
        }
    }
    assert_eq!(rows.len(), c);
    assert_eq!(
        p,
        if M == 30208 {
            312_512_500
        } else {
            4_999_816_593
        }
    );
    let mut bench = Bench::<M>::new();
    let mut phase = Phases::new();
    let budget = Reservation::adaptive::<M>(c, p);

    for i in 0..6 {
        let mut short = budget;
        let field = match i {
            0 => &mut short.scratch_bytes,
            1 => &mut short.packed_reads,
            2 => &mut short.packed_writes,
            3 => &mut short.owner_reads,
            4 => &mut short.cursor_accesses,
            _ => &mut short.prefix_accesses,
        };
        *field -= 1;
        bench.table.0.fill(0x77);
        assert_eq!(
            bench
                .candidate::<false>(&rows, c, p, short, &mut phase)
                .unwrap_err(),
            Denied::Resources
        );
        assert!(bench.table.0.iter().all(|&x| x == 0x77));
    }
    assert_eq!(
        bench
            .candidate::<false>(&rows, c, p - 1, budget, &mut phase)
            .unwrap_err(),
        Denied::Cost
    );
    let w = bench
        .candidate::<false>(&rows, c, p, budget, &mut phase)
        .unwrap();
    assert!(w.route == "radix" && w.probes == p && bench.table.0 == expect.0);
    assert_eq!(audit(&bench.table, &rows, w), w.c);
    let heap = bench.table.heap(&rows, c, p).unwrap();
    assert!(heap.probes == p && bench.table.0 == expect.0);
    // Deliberate stop on the quadratic scalar case, no claim of a timed ratio.
    assert_eq!(
        bench.table.scalar(&rows, 16 * c as u64).unwrap_err(),
        Denied::Cost
    );
    if time {
        for round in 0..34 {
            let mut times = [0u64; 4];
            for i in 0..4 {
                let k = if round % 2 == 0 { i } else { 3 - i };
                let available = black_box(budget);
                let input = black_box(rows.as_slice());
                let start = Instant::now();
                let result = match k {
                    0 => bench.candidate::<false>(input, c, p, available, &mut phase),
                    1 => bench.candidate::<false>(input, c, p - 1, available, &mut phase),
                    2 => bench.table.heap(input, c, p),
                    _ => bench.table.scalar(input, 16 * c as u64),
                };
                black_box((&bench.table.0, &result));
                times[k] = start.elapsed().as_nanos() as u64;
                if k % 2 == 0 {
                    assert!(result.unwrap().probes == p && bench.table.0 == expect.0);
                } else {
                    assert_eq!(result.unwrap_err(), Denied::Cost)
                }
            }
            if round >= 2 {
                let [accept, deny, heap, stop] = times;
                println!("{M},{},{c},{p},{accept},{deny},{heap},{stop}", round - 2);
            }
        }
    }
    eprintln!(
        "M={M} pathology P={p} wrap={} radix exact, P-1 denied, short lease denied",
        w.c
    );
}

fn verify<const M: usize>() {
    let mut b = Bench::<M>::new();
    let c = Table::<M>::CAP;
    let mut phase = Phases::new();
    for case in CASES {
        let (rows, n) = fixture::<M>(case, 0x12345678);
        let limit = 16 * n as u64;
        let w = b.table.by_id(&rows, &mut b.order, limit).unwrap();
        let p = w.probes;
        let expected = b.table.0.clone();
        let wraps = audit(&b.table, &rows, w);
        if case == "wrapped" {
            assert!(wraps > 0 && p == 11 * n as u64)
        }
        let budget = Reservation::adaptive::<M>(n, p);
        for cap in [p - 1, p] {
            for k in 0..5 {
                b.table.0.fill(0xa5);
                let result = match k {
                    0 => b.table.scalar(&rows, cap),
                    1 => b.table.heap(&rows, n, cap),
                    2 => b.table.radix(&rows, n, cap),
                    3 => b.table.fast::<false>(
                        &rows,
                        n,
                        &mut b.cursors,
                        &mut b.flags,
                        cap,
                        &mut phase,
                    ),
                    _ => b.candidate::<false>(&rows, n, cap, budget, &mut phase),
                };
                if cap < p {
                    assert_eq!(result.unwrap_err(), Denied::Cost)
                } else {
                    let got = result.unwrap();
                    assert_eq!(got.probes, p);
                    assert!(b.table.0 == expected, "{M} {case} {k}");
                    if !got.route.is_empty() {
                        assert_eq!(got.c, wraps)
                    }
                }
            }
        }
    }

    // Selector routes. Low load keeps the direct route despite a few repeated homes. The probe
    // cost is reported on both routes, and only consecutive IDs skip the probe.
    for case in CASES {
        for round in 0..4u32 {
            let (rows, n) = fixture::<M>(case, 0x0bad_5eed ^ round.wrapping_mul(0x7f4a7c15));
            let cap = 16 * n as u64;
            let budget = Reservation::adaptive::<M>(n, cap);
            let w = b.candidate::<false>(&rows, n, cap, budget, &mut phase).unwrap();
            let limit = if case == "sparse" { 256 } else { c as u64 / 32 };
            match case {
                "sequential" => assert_eq!((w.route, w.prefix), ("", 0)),
                "injective" | "sparse" => assert_eq!((w.route, w.prefix), ("", limit)),
                _ => assert!(w.route == "cursor" && (2..=limit).contains(&w.prefix)),
            }
            let expected = b.table.0.clone();
            let ids: Vec<u32> = rows.iter().map(|r| r.id).collect();
            let lease = Reservation::columnar::<M>(n, cap);
            let soa = b.columnar(&ids, n, cap, lease).unwrap();
            assert!(b.table.0 == expected && soa.probes == w.probes && soa.route == "cursor_soa");
            assert_eq!(b.columnar(&ids, n, w.probes - 1, lease).unwrap_err(), Denied::Cost);
            assert_eq!(b.columnar(&ids, n, cap, budget).unwrap_err(), Denied::Resources);
        }
    }

    // Counts 16/17, capacity 4095/4096 in the first sweep and in the
    // correction across the cut, plus different heavy MSD subtrees.
    for (n, group, start) in [
        (0, 1, 0),
        (1, 1, 0),
        (16, 16, M - 1),
        (17, 17, M - 1),
        (8190, 2, 0),
        (8192, 2, 0),
        (8190, 2, M - 2048),
        (8192, 2, M - 2048),
        (8200, 40, M - 91),
    ] {
        let mut rows = vec![Hot::default(); c];
        for i in 0..n {
            rows[i].id = from_bucket::<M>((start + i / group) % M, i % group);
        }
        Rng(0xf2b1).shuffle(&mut rows);
        let cap = (c as u64).pow(2);
        let heap = b.table.heap(&rows, n, cap).unwrap();
        let expected = b.table.0.clone();
        let w = b
            .table
            .fast::<false>(&rows, n, &mut b.cursors, &mut b.flags, cap, &mut phase)
            .unwrap();
        assert_eq!(
            w.route,
            if group > 16 || n == 8192 {
                "radix"
            } else {
                "cursor"
            }
        );
        assert!(b.table.0 == expected && w.probes == heap.probes);
        assert_eq!(b.table.radix(&rows, n, cap).unwrap().probes, w.probes);
        assert!(b.table.0 == expected);
        let ids: Vec<u32> = rows.iter().map(|r| r.id).collect();
        let soa = b.columnar(&ids, n, cap, Reservation::columnar::<M>(n, cap)).unwrap();
        assert_eq!(soa.route == "radix", w.route == "radix");
        assert!(b.table.0 == expected && soa.probes == w.probes);
    }
    // A collision-free sample must not turn the remaining scalar attempt
    // into an unbounded quadratic walk under a generous logical cap.
    let mut rows = vec![Hot::default(); c];
    for i in 0..c {
        let b = if i < c / 32 { i } else { M - 1 - i / 20000 };
        rows[i].id = from_bucket::<M>(b, i % 20000);
    }
    for n in [c, c / 2] {
        rows[n..].fill(Hot::default());
        let cap = (c as u64).pow(2);
        let budget = Reservation::adaptive::<M>(n, cap);
        let w = b
            .candidate::<false>(&rows, n, cap, budget, &mut phase)
            .unwrap();
        assert_eq!(w.route, "radix");
        let expected = b.table.0.clone();
        assert_eq!(b.table.heap(&rows, n, cap).unwrap().probes, w.probes);
        assert!(b.table.0 == expected);
    }
    // Ensure a 16th tie carrying a low-field displacement of 4095
    // recovers both fields correctly even when they overflow together.
    let mut rows = vec![Hot::default(); c];
    for i in 0..8160 {
        rows[i].id = from_bucket::<M>(i / 2, i % 2);
    }
    for j in 0..16 {
        rows[8160 + j].id = from_bucket::<M>(4080, 15 - j)
    }
    let n = 8176;
    let cap = (c as u64).pow(2);
    let w = b.table.heap(&rows, n, cap).unwrap();
    let expected = b.table.0.clone();
    let fast = b
        .table
        .fast::<false>(&rows, n, &mut b.cursors, &mut b.flags, cap, &mut phase)
        .unwrap();
    assert!(fast.route == "cursor" && fast.probes == w.probes && b.table.0 == expected);
    // BUG-04 regression controls:
    // 1. N just below old 95% threshold (e.g. 94,999 for 100k) must route to cursor, not scalar.
    // 2. Starter-NPC trap (first 16 IDs sequential 1..=16, rest random) must route to cursor.
    {
        let (mut trap_rows, _) = fixture::<M>("random", 0x99887766);
        for i in 0..16 {
            trap_rows[i].id = (i + 1) as u32;
        }
        // Make sure remaining IDs don't collide with 1..=16.
        for r in &mut trap_rows[16..] {
            if r.id <= 16 {
                r.id += 1_000_000;
            }
        }
        let cap = 16 * c as u64;
        let budget = Reservation::adaptive::<M>(c, cap);
        let w = b.candidate::<false>(&trap_rows, c, cap, budget, &mut phase).unwrap();
        assert_eq!(w.route, "cursor");
        let n_cliff = 19 * c / 20 - 1; // 94,999 for 100k, 23,749 for 25k
        trap_rows[n_cliff..].fill(Hot::default());
        let cap_c = 16 * n_cliff as u64;
        let budget_c = Reservation::adaptive::<M>(n_cliff, cap_c);
        let wc = b
            .candidate::<false>(&trap_rows, n_cliff, cap_c, budget_c, &mut phase)
            .unwrap();
        assert_eq!(wc.route, "cursor");
    }
    // BUG-WS-P0-13 regression controls:
    // 1. 50%-populated sequential prefix `rows[0..c/2]` MUST match `looks_sequential`!
    // 2. A 29%-populated colliding world (`n < 30% * CAP`) must leave the direct route within 256 probes.
    // 3. Columnar `fast_soa(&ids)` & `pack_16x18b_aligned` MUST match scalar Robin Hood bit-for-bit (`memcmp == 0`)!
    {
        let n_half = c / 2;
        let mut seq_half = vec![Hot::default(); c];
        for i in 0..n_half {
            seq_half[i].id = (i + 1) as u32;
        }
        assert!(Table::<M>::looks_sequential(&seq_half, n_half));
        let cap_h = 16 * n_half as u64;
        let budget_h = Reservation::adaptive::<M>(n_half, cap_h);
        let w_sc = b.table.scalar(&seq_half, cap_h).unwrap();
        let exp_h = b.table.0.clone();
        b.table.0.fill(0xa5);
        let w_ad = b.candidate::<false>(&seq_half, n_half, cap_h, budget_h, &mut phase).unwrap();
        assert_eq!(w_ad.probes, w_sc.probes);
        assert_eq!(b.table.0, exp_h);

        let n_29 = (29 * c) / 100;
        let mut col_29 = vec![Hot::default(); c];
        for i in 0..n_29 {
            col_29[i].id = from_bucket::<M>(M - 1 - (i / 1000), i % 1000);
        }
        let cap_29 = (c as u64).pow(2);
        let budget_29 = Reservation::adaptive::<M>(n_29, cap_29);
        let w_29 = b.candidate::<false>(&col_29, n_29, cap_29, budget_29, &mut phase).unwrap();
        assert!(w_29.prefix > 0 && w_29.prefix <= 256, "29% colliding world must trigger <=256 probe cut");
        assert!(w_29.route == "radix" || w_29.route == "cursor");
        let exp_29 = b.table.0.clone();
        assert_eq!(b.table.heap(&col_29, n_29, cap_29).unwrap().probes, w_29.probes);
        assert_eq!(b.table.0, exp_29);

        // Verify columnar SoA rebuild parity against scalar Robin Hood on random full world.
        let (rand_rows, rand_n) = fixture::<M>("random", 0x55AA_1234);
        let rand_ids: Vec<u32> = rand_rows.iter().map(|r| r.id).collect();
        let cap_r = 16 * rand_n as u64;
        let w_r = b.table.scalar(&rand_rows, cap_r).unwrap();
        let exp_r = b.table.0.clone();
        b.table.0.fill(0x33);
        let w_soa = b.columnar(&rand_ids, rand_n, cap_r, Reservation::columnar::<M>(rand_n, cap_r)).unwrap();
        assert_eq!(w_soa.probes, w_r.probes);
        assert_eq!(b.table.0, exp_r);

        // Verify 16x18b = 36 B aligned word-merging packer bit-exactness against `Table<120832>::put`.
        if M == 120832 {
            let mut vals = [0u32; 16];
            for i in 0..16 {
                vals[i] = ((i as u32 + 1) * 16381) & 0x3_ffff;
            }
            let mut packed = [0u8; 36];
            Table::<M>::pack_16x18b_aligned(&mut packed, &vals);
            let mut ref_t = Table::<M>::new();
            for i in 0..16 {
                ref_t.put(i, vals[i]);
            }
            assert_eq!(&packed[..], &ref_t.0[..36]);
        }
    }
    pathological::<M>(false);
    eprintln!("M={M} exact checked");
}

fn timed<const M: usize>(pairs: usize) {
    let mut b = Bench::<M>::new();
    let mut phase = Phases::new();
    for case in CASES {
        for round in 0..pairs + 2 {
            let seed = 0x1234_5678 ^ (round as u32).wrapping_mul(0x7f4a7c15);
            let (rows, n) = fixture::<M>(case, seed);
            let cap = 16 * n as u64;
            let budget = black_box(Reservation::adaptive::<M>(n, cap));
            let columnar = black_box(Reservation::columnar::<M>(n, cap));
            let ids: Vec<u32> = rows.iter().map(|r| r.id).collect();
            let mut elapsed = [0u64; 6];
            let mut work = [Work::default(); 6];
            // Independent oracle values, then alternate the entire method
            // sequence. The benchmark keeps one output per invocation.
            let check = b.table.by_id(&rows, &mut b.order, cap).unwrap();
            let expected = b.table.0.clone();
            let wraps = audit(&b.table, &rows, check);
            for i in 0..6 {
                let k = if round % 2 == 0 { i } else { 5 - i };
                let input = black_box(rows.as_slice());
                let column = black_box(ids.as_slice());
                let start = Instant::now();
                let result = match k {
                    0 => b.table.scalar(input, cap),
                    1 => b.candidate::<false>(input, n, cap, budget, &mut phase),
                    2 => b.table.by_id(input, &mut b.order, cap),
                    3 => b.table.radix(input, n, cap),
                    4 => b.table.heap(input, n, cap),
                    _ => b.columnar(column, n, cap, columnar),
                };
                black_box((&b.table.0, &result));
                elapsed[k] = start.elapsed().as_nanos() as u64;
                work[k] = result.unwrap();
                assert!(b.table.0 == expected && work[k].probes == check.probes);
                if !work[k].route.is_empty() {
                    assert_eq!(work[k].c, wraps)
                }
            }
            // Companion pass records timings by phase separately from the
            // uninstrumented whole. The direct route has no cursor phases.
            phase = Phases::new();
            let traced = b
                .candidate::<true>(&rows, n, cap, budget, &mut phase)
                .unwrap();
            assert!(
                b.table.0 == expected
                    && traced.probes == check.probes
                    && traced.route == work[1].route
                    && traced.prefix == work[1].prefix
            );
            if round < 2 {
                continue;
            }
            let route = if traced.route == "" {
                "direct"
            } else {
                traced.route
            };
            let [direct, adaptive, by_id, radix, heap, soa] = elapsed;
            let [select, count, sweep, place] = phase.t;
            println!(
                "{M},{case},{},{seed},{n},{route},{},{wraps},{},{},{},{direct},{adaptive},{by_id},{radix},{heap},{soa},{select},{count},{sweep},{place}",
                round - 2,
                check.probes,
                work[0].moves,
                traced.moves,
                traced.prefix
            );
        }
    }
}
fn main() {
    match std::env::args().nth(1).as_deref() {
        None | Some("--check") => {
            verify::<30208>();
            verify::<120832>();
        }
        Some("--bench") => {
            println!(
                "m,case,pair,seed,n,route,probes,wrap,direct_moves,adaptive_moves,prefix_probes,direct_ns,adaptive_ns,by_id_ns,radix_ns,heap_ns,soa_ns,select_ns,count_ns,sweep_ns,place_ns"
            );
            timed::<30208>(32);
            timed::<120832>(32);
        }
        Some("--stress") => {
            println!("m,pair,n,probes,adaptive_accept_ns,adaptive_deny_ns,heap_ns,direct_stop_ns");
            pathological::<30208>(true);
            pathological::<120832>(true);
        }
        _ => panic!("use --check, --bench or --stress"),
    }
}
