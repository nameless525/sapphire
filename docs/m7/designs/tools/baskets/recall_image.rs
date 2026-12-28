//! Scan every capacity's next pick and save a minimal whole-word image.
//!
//! This is an offline continuation on one fixed input stream. Its exact
//! reachability test does not authenticate a producer, inventory or history.
use super::{Fault, Membership, Shelves};

fn least(bits: &[u64], cursor: &mut usize, limit: usize) -> usize {
    while *cursor < bits.len() {
        let word = bits[*cursor];
        if word != 0 {
            return *cursor * 64 + word.trailing_zeros() as usize + 1;
        }
        *cursor += 1;
    }
    limit + 1
}

impl<const W: usize> Shelves<W> {
    /// Visit the largest queue backwards. H is the smallest rank not yet
    /// assigned. At k=max(gate,H) some item this old or older survives.
    /// By the suffix rule this eligible item must survive too. Thus k is
    /// its exact rank. When k=H it is head until the next older minimum.
    /// A cursor never retreats. O(W + live items), 8W bytes of scratch.
    pub fn memberships(&self, mut visit: impl FnMut(Membership)) {
        let mut open = self.occupied;
        let mut cursor = 0;
        let mut h = least(&open, &mut cursor, self.limit);
        for b in (self.head..self.end.div_ceil(64)).rev() {
            let mut bits = self.live[b];
            while bits != 0 {
                let bit = 63 - bits.leading_zeros() as usize;
                bits ^= 1 << bit;
                let first = h.max(self.gates[b][bit] as usize);
                let i = first - 1;
                debug_assert!(i < self.limit && open[i / 64] & (1 << (i % 64)) != 0);
                open[i / 64] ^= 1 << (i % 64);
                let head_through = if first == h {
                    h = least(&open, &mut cursor, self.limit);
                    Some(h - 1)
                } else {
                    None
                };
                visit(Membership {
                    serial: self.ids[b][bit],
                    first,
                    head_through,
                });
            }
        }
        debug_assert_eq!(h, self.limit + 1);
    }

    /// Logical u64 words. The first word is the last offered serial, even
    /// after a refusal. Word j is the serial first held at capacity j,
    /// or zero. Caller owns K+1 words. Wrong length leaves them untouched.
    pub fn image(&self, dst: &mut [u64]) -> Result<(), Fault> {
        if dst.len() != self.limit + 1 {
            return Err(Fault::Image);
        }
        dst[0] = self.last;
        dst[1..].fill(0);
        self.memberships(|m| dst[m.first] = m.serial);
        Ok(())
    }

    /// Accept exactly the images reachable by *some* legal fixed tape of
    /// offers, withdrawals and arbitrary recalls, with positive, strictly
    /// increasing u64 serials. See expiry.md. No trial state escapes on
    /// failure. A caller wishing to pin a particular tape must replay it.
    pub fn from_image(limit: usize, src: &[u64]) -> Result<Self, Fault> {
        let mut out = Self::new(limit)?;
        if src.len() != limit + 1 {
            return Err(Fault::Image);
        }
        out.last = src[0];
        // Reuse the pending gate array for a permutation by serial.
        // append() only replaces the entry already consumed at that step.
        let order = out.gates.as_flattened_mut();
        let mut n = 0;
        for (rank, &id) in src.iter().enumerate().skip(1) {
            if id != 0 {
                if id > src[0] {
                    return Err(Fault::Image);
                }
                order[n] = rank as u16;
                n += 1;
            }
        }
        order[..n].sort_unstable_by_key(|&rank| src[rank as usize]);
        let mut lost = 0;
        let mut previous = 0;
        for i in 0..n {
            let rank = out.gates.as_flattened()[i] as usize;
            let id = src[rank];
            if id <= previous {
                return Err(Fault::Image);
            }
            // Missing IDs can extend the highest occupied prefix. A live
            // item that instead replaces a placeholder costs one such
            // opportunity. The sum is <= 2K even for id == u64::MAX.
            let need = rank as u64 + lost;
            if id < need {
                return Err(Fault::Image);
            }
            lost += u64::from(id > need);
            previous = id;
            out.append(id, rank as u16);
            out.flip(rank);
        }
        Ok(out)
    }
}
