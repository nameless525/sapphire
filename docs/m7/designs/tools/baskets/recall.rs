//! All FIFO sizes 0..=K on the same fixed offers, withdrawals and arbitrary
//! serial recalls. The stores start empty. No expiration order is required.
//! Use Shelves::<{words(K)}>::new(K) for 1 <= K <= 4096. W chronological
//! words hold up to 2K positions.
//! No allocator or past journal is needed by the index.
#![forbid(unsafe_code)]

mod recall_bench;
mod recall_checks;
mod recall_image;

const LEVELS: usize = 12;
pub const MAX_CAPACITY: usize = 1 << LEVELS;

pub const fn words(limit: usize) -> usize {
    limit.div_ceil(32)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    Capacity,
    Workspace,
    Serial,
    Index,
    Image,
}

/// The serial is present in capacities first..=K. If it is a head
/// anywhere, it is the head throughout first..=head_through, inclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Membership {
    pub serial: u64,
    pub first: usize,
    pub head_through: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pick {
    pub first: Option<usize>,
    pub serial: Option<u64>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Shelves<const W: usize> {
    limit: usize,
    levels: usize,
    last: u64,
    served_through: u64,
    occupied: [u64; W], // bit j-1 is stock(j) - stock(j-1)
    head: usize,        // first possibly live word
    end: usize,         // next chronological position
    ids: [[u64; 64]; W],
    gates: [[u16; 64]; W], // immutable admission threshold, zero if dead
    live: [u64; W],
    ceiling: [u16; W],          // upper bound on every live gate in this word
    planes: [[u64; W]; LEVELS], // bit d of gate - 1, read under live
}

impl<const W: usize> Shelves<W> {
    pub fn new(limit: usize) -> Result<Self, Fault> {
        if !(1..=MAX_CAPACITY).contains(&limit) {
            return Err(Fault::Capacity);
        }
        if W < words(limit) {
            return Err(Fault::Workspace);
        }
        Ok(Self {
            limit,
            levels: limit.next_power_of_two().ilog2() as usize,
            last: 0,
            served_through: 0,
            occupied: [0; W],
            head: 0,
            end: 0,
            ids: [[0; 64]; W],
            gates: [[0; 64]; W],
            live: [0; W],
            ceiling: [0; W],
            planes: [[0; W]; LEVELS],
        })
    }

    fn first(&self, vacancy: bool) -> Option<usize> {
        for (b, &word) in self.occupied[..self.limit.div_ceil(64)].iter().enumerate() {
            let eligible = if vacancy { !word } else { word };
            if eligible != 0 {
                let j = b * 64 + eligible.trailing_zeros() as usize + 1;
                return (j <= self.limit).then_some(j);
            }
        }
        None
    }

    fn flip(&mut self, j: usize) {
        let i = j - 1;
        self.occupied[i / 64] ^= 1 << (i % 64);
    }

    fn count(&self, k: usize) -> usize {
        let b = k / 64; // W always includes this word, even on a boundary.
        let part = self.occupied[b] & ((1 << (k % 64)) - 1);
        let full: u32 = self.occupied[..b].iter().map(|w| w.count_ones()).sum();
        (full + part.count_ones()) as usize
    }

    pub fn stock(&self, k: usize) -> Result<usize, Fault> {
        if k > self.limit {
            return Err(Fault::Capacity);
        }
        Ok(self.count(k))
    }

    fn append(&mut self, id: u64, gate: u16) {
        let (b, i) = (self.end / 64, self.end % 64);
        self.end += 1;
        self.ids[b][i] = id;
        self.gates[b][i] = gate;
        self.ceiling[b] = self.ceiling[b].max(gate);
        self.live[b] |= 1 << i;
        let mut bits = gate - 1;
        while bits != 0 {
            self.planes[bits.trailing_zeros() as usize][b] |= 1 << i;
            bits &= bits - 1;
        }
    }

    // At most K survivors. A forward copy cannot overwrite an unread
    // position. At least K further appends fit before the next rebuild.
    fn compact(&mut self) {
        self.live.fill(0);
        self.ceiling.fill(0);
        self.planes[..self.levels].fill([0; W]);
        let old = self.head * 64..self.end;
        self.head = 0;
        self.end = 0;
        for p in old {
            let a = self.gates.as_flattened()[p];
            if a != 0 {
                self.append(self.ids.as_flattened()[p], a);
            }
        }
    }

    /// Consume a strictly increasing positive serial even on a full refusal.
    /// The returned threshold is the first store to accept, if any.
    pub fn offer(&mut self, id: u64) -> Result<Option<usize>, Fault> {
        if id <= self.last {
            return Err(Fault::Serial);
        }
        self.last = id;
        let Some(a) = self.first(true) else {
            return Ok(None);
        };
        if self.end == 2 * self.limit {
            self.compact();
        }
        self.append(id, a as u16);
        self.flip(a);
        Ok(Some(a))
    }

    fn remove(&mut self, p: usize, j: usize) {
        self.flip(j);
        self.gates.as_flattened_mut()[p] = 0;
        self.live[p / 64] ^= 1 << (p % 64);
        while self.head < self.end / 64 && self.live[self.head] == 0 {
            self.head += 1;
        }
    }

    /// Serve the oldest at each nonempty size. Only the largest store's
    /// head disappears from the chronological index.
    pub fn serve(&mut self) -> Option<usize> {
        let j = self.first(false)?;
        let p = self.head * 64 + self.live[self.head].trailing_zeros() as usize;
        self.served_through = self.last;
        self.remove(p, j);
        Some(j)
    }

    /// Inspect as many sizes as desired with item(k, 0) before one serve.
    /// This shortcut reports one such identity and performs that serve.
    pub fn serve_at(&mut self, k: usize) -> Result<Pick, Fault> {
        let serial = self.item(k, 0)?;
        Ok(Pick {
            first: self.serve(),
            serial,
        })
    }

    // Search the first k >= admission with stock(k) > #newer admitted at k.
    // Its truth is monotone. The difference itself need not be. At each bit
    // 'same' holds newer live positions with the chosen high bits of gate-1.
    // 'below' counts those with an already smaller prefix.
    fn rank(&self, p: usize, a: usize) -> usize {
        // Only a service can move a surviving threshold. Also return
        // immediately if even every newer slot would leave room at a.
        if self.ids.as_flattened()[p] > self.served_through || self.count(a) >= self.end - p {
            return a;
        }
        let start = p / 64;
        let end = self.end.div_ceil(64);
        let mut scratch = [0u64; W];
        let same = &mut scratch[..end - start];
        same.copy_from_slice(&self.live[start..end]);
        same[0] &= (!1u64) << (p % 64); // skip p without a shift by 64
        let mut below = 0u32;
        let mut prefix = 0;
        for d in (0..self.levels).rev() {
            let mid = prefix + (1 << d);
            if mid >= self.limit {
                continue;
            }
            let row = &self.planes[d][start..end];
            let mut total = below;
            for (&x, &y) in same.iter().zip(row) {
                total += (x & !y).count_ones();
            }
            let right = mid < a || self.count(mid) <= total as usize;
            if right {
                prefix = mid;
                below = total;
            }
            let invert = if right { 0 } else { !0 };
            for (x, &y) in same.iter_mut().zip(row) {
                *x &= y ^ invert;
            }
        }
        prefix + 1
    }

    fn active(&self, id: u64) -> Result<Option<(usize, usize)>, Fault> {
        if id == 0 || id > self.last {
            return Err(Fault::Serial);
        }
        let Ok(p) = self.ids.as_flattened()[..self.end].binary_search(&id) else {
            return Ok(None);
        };
        let gate = self.gates.as_flattened()[p] as usize;
        Ok((gate != 0).then_some((p, gate)))
    }

    /// First size retaining this serial. A gap, refusal or departed ID is absent.
    pub fn retained(&self, id: u64) -> Result<Option<usize>, Fault> {
        Ok(self.active(id)?.map(|(p, a)| self.rank(p, a)))
    }

    pub fn recall(&mut self, id: u64) -> Result<Option<usize>, Fault> {
        let Some((p, a)) = self.active(id)? else {
            return Ok(None);
        };
        let j = self.rank(p, a);
        self.remove(p, j);
        Ok(Some(j))
    }

    fn eligible(&self, k: usize, b: usize) -> u64 {
        let mut higher = 0;
        if k < self.ceiling[b] as usize {
            // Compare gate-1 > k-1 low bits first. A higher differing
            // bit overrides the accumulated result at that position.
            for (d, row) in self.planes[..self.levels].iter().enumerate() {
                if (k - 1) & (1 << d) == 0 {
                    higher |= row[b];
                } else {
                    higher &= row[b];
                }
            }
        }
        self.live[b] & !higher
    }

    /// Inverse of item. Count eligible live successors, then check whether
    /// the serial itself lies inside the retained suffix.
    pub fn position(&self, k: usize, id: u64) -> Result<Option<usize>, Fault> {
        let size = self.stock(k)?;
        let Some((p, a)) = self.active(id)? else {
            return Ok(None);
        };
        if a > k {
            return Ok(None);
        }
        let start = p / 64;
        let mut newer = (self.eligible(k, start) & ((!1u64) << (p % 64))).count_ones();
        for b in start + 1..self.end.div_ceil(64) {
            newer += self.eligible(k, b).count_ones();
        }
        Ok(size.checked_sub(1 + newer as usize))
    }

    /// Zero-based position in FIFO order. Each k-store is the last stock(k)
    /// live entries with gate <= k. Walk these words from newest to oldest.
    pub fn item(&self, k: usize, index: usize) -> Result<Option<u64>, Fault> {
        let size = self.stock(k)?;
        if index > self.limit {
            return Err(Fault::Index);
        }
        if index >= size {
            return Ok(None);
        }
        let mut n = size - index;
        for b in (self.head..self.end.div_ceil(64)).rev() {
            let mut eligible = self.eligible(k, b);
            let count = eligible.count_ones() as usize;
            if count >= n {
                for _ in n..count {
                    eligible &= eligible - 1;
                }
                return Ok(Some(self.ids[b][eligible.trailing_zeros() as usize]));
            }
            n -= count;
        }
        unreachable!("stock exceeds eligible live offers")
    }
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    let arg = args.next();
    match (arg.as_deref().map(|a| a.to_str()), args.next()) {
        (None | Some(Some("--check")), None) => recall_checks::check(),
        (Some(Some("--bench")), None) => recall_bench::bench(),
        (Some(Some("--bench-image")), None) => recall_bench::images(),
        _ => {
            eprintln!("usage: recall [--check|--bench|--bench-image]");
            std::process::exit(2);
        }
    }
}
