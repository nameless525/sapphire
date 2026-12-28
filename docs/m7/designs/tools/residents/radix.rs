// CompactReverseMap v1. Reuse only the private output table before publication.
// The validated row image has unique nonzero IDs, with zero for inactive slots.
impl<const M: usize> Table<M> {
    #[inline(always)]
    fn tmp(&self, i: usize) -> u32 {
        u32::from_le_bytes(self.0[4 * i..4 * i + 4].try_into().unwrap())
    }
    #[inline(always)]
    fn set_tmp(&mut self, i: usize, x: u32) {
        self.0[4 * i..4 * i + 4].copy_from_slice(&x.to_le_bytes());
    }
    // Heavy groups split first by home, then by the four unsigned ID bytes.
    // Each digit gets starts and ends disjoint from its parent's interval.
    fn heavy_group(
        &mut self,
        rows: &[Hot],
        start: usize,
        stop: usize,
        scratch: usize,
        shift: usize,
    ) {
        if shift != 32 && stop - start <= 16 {
            for i in start + 1..stop {
                let slot = self.get(i);
                let id = Self::id(rows, slot);
                let mut d = i;
                while d > start {
                    let other = self.get(d - 1);
                    if Self::id(rows, other) < id {
                        break;
                    }
                    self.put(d, other);
                    d -= 1;
                }
                self.put(d, slot);
            }
            return;
        }
        let radix = if shift == 32 { 128 } else { 256 };
        let digit = |slot| {
            let id = Self::id(rows, slot);
            if shift == 32 {
                home::<M>(hash(id)) % 128
            } else {
                ((id >> shift) & 255) as usize
            }
        };
        self.0[4 * scratch..4 * (scratch + radix)].fill(0);
        for j in start..stop {
            let b = scratch + digit(self.get(j));
            self.set_tmp(b, self.tmp(b) + 1);
        }
        let mut p = start as u32;
        for b in scratch..scratch + radix {
            let count = self.tmp(b);
            self.set_tmp(b, p);
            p += count;
            self.set_tmp(b + radix, p);
        }
        let mut lo = start;
        for b in scratch..scratch + radix {
            let hi = self.tmp(b + radix) as usize;
            let mut current = self.tmp(b) as usize;
            while current < hi {
                let mut item = self.get(current);
                loop {
                    let d = scratch + digit(item);
                    if d == b {
                        break;
                    }
                    let pos = self.tmp(d);
                    self.set_tmp(d, pos + 1);
                    let other = self.get(pos as usize);
                    self.put(pos as usize, item);
                    item = other;
                }
                self.put(current, item);
                current += 1;
            }
            if hi - lo > 1 && shift != 0 {
                self.heavy_group(rows, lo, hi, scratch + 2 * radix, shift - 8);
            }
            lo = hi;
        }
    }
    fn radix(&mut self, rows: &[Hot], n: usize, cap: u64) -> Result<Work, Denied> {
        const B: usize = 128;
        let groups = M / B;
        let max_rows = if M == 30208 { 1800 } else { 7200 };
        let base = M - n;
        assert!(4 * (groups + (B + max_rows).max(2 * B + 4 * 512)) <= base * Self::B / 8);
        // Counts become absolute cursors, then group ends after scatter.
        self.0[..4 * groups].fill(0);
        for row in rows {
            if row.id != 0 {
                let k = home::<M>(hash(row.id)) / B;
                self.set_tmp(k, self.tmp(k) + 1);
            }
        }
        let mut p = base as u32;
        for k in 0..groups {
            let cnt = self.tmp(k);
            self.set_tmp(k, p);
            p += cnt;
        }
        assert_eq!(p, M as u32);
        for (slot, row) in rows.iter().enumerate() {
            if row.id != 0 {
                let k = home::<M>(hash(row.id)) / B;
                let dest = self.tmp(k);
                self.set_tmp(k, dest + 1);
                self.put(dest as usize, (slot + 1) as u32);
            }
        }
        let mut start = base;
        let mut end = 0usize;
        let mut work = Work::default();
        for group in 0..groups {
            let stop = self.tmp(group) as usize;
            let len = stop - start;
            if len == 0 {
                continue;
            }
            let mut heavy = len > max_rows;
            if !heavy {
                self.0[4 * groups..4 * (groups + B)].fill(0);
                for j in 0..len {
                    let slot = self.get(start + j);
                    let h = home::<M>(hash(Self::id(rows, slot)));
                    let k = groups + h % B;
                    let count = self.tmp(k) + 1;
                    self.set_tmp(k, count);
                    heavy |= count > 16;
                    self.set_tmp(groups + B + j, ((h % B) as u32) << 18 | slot);
                }
            }
            if heavy {
                self.heavy_group(rows, start, stop, groups, 32);
                for i in start..stop {
                    end = end.max(home::<M>(hash(Self::id(rows, self.get(i))))) + 1;
                }
            } else {
                let mut cursor = start;
                for j in 0..B {
                    let count = self.tmp(groups + j) as usize;
                    self.set_tmp(groups + j, (cursor << 5) as u32);
                    end = end.max(group * B + j) + count;
                    cursor += count;
                }
                // For each exact home the existing IDs form a sorted prefix.
                for j in 0..len {
                    let entry = self.tmp(groups + B + j);
                    let slot = entry & Self::MASK;
                    let k = groups + (entry >> 18) as usize;
                    let off = self.tmp(k);
                    self.set_tmp(k, off + 33);
                    let mut dest = (off >> 5) as usize;
                    let id = Self::id(rows, slot);
                    for _ in 0..(off & 31) {
                        let prev = self.get(dest - 1);
                        if Self::id(rows, prev) < id {
                            break;
                        }
                        self.put(dest, prev);
                        dest -= 1;
                        work.moves += 1;
                    }
                    self.put(dest, slot);
                }
            }
            start = stop;
        }

        let c = end.saturating_sub(M);
        work.c = c;
        work.route = "radix";
        self.scatter(rows, base, c, cap, work)
    }
}
