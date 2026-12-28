//! Six closes, oldest first. 00 unknown, 01 watched without a shared spell,
//! 10 shared spell. This computes a private decision boundary, never consent.

pub const MET: u16 = 2;
pub const MISS: u16 = 1;
pub const K: u64 = 6;
const MASK: u16 = (1 << (2 * K)) - 1;

pub fn append(h: u16, observation: u16) -> u16 {
    ((h << 2) | observation) & MASK
}

pub fn notice(h: u16) -> bool {
    h & 63 == (MET << 4 | MISS << 2 | MISS) && (h & 0b101010_000000).count_ones() >= 2
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stop {
    pub used: u64,
    pub history: u16,
    pub wake: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Rule {
    pub p: u32, // watch period
    pub w: u32, // watch duration
    pub q: u32, // visit period
    pub h: u32, // visit duration
    pub b: u32, // visit phase
    pub r: u32, // minimum shared duration
}

impl Rule {
    // The owner must have certified *all* visits and watch coverage through
    // the last close, including visits already in progress at the first cut.
    pub fn span(self, start: u64, history: u16, n: u64) -> Option<Orbit> {
        let Rule { p, w, q, h, b, r } = self;
        if !(0 < r && r <= w && w <= p && r <= h && h < q && b < q)
            || history > MASK
            || (history & (history >> 1)) & 0x555 != 0
        {
            return None;
        }
        if n != 0 {
            start
                .checked_add((n - 1).checked_mul(p as u64)?)?
                .checked_add(w as u64)?;
        }
        let m = q as u64;
        Some(Orbit {
            x: (start % m + (w - r) as u64 + m - b as u64) % m,
            d: p as u64 % m,
            m,
            len: m.min((w - r) as u64 + (h - r) as u64 + 1),
        })
    }
}

/// Least index n with z = x + n*d - k*m in [0,width). At any depth a
/// solution (n,k) maps to the original index c + b*n + e*k. See README.
pub fn first(mut x: i64, mut d: i64, mut m: i64, mut width: i64) -> Option<u64> {
    debug_assert!(0 <= x && x < m && 0 <= d && d < m && 0 < width && width <= m);
    debug_assert!(m <= u32::MAX as i64);
    let (mut c, mut b, mut e) = (0, 1, 0);
    let original = m;
    loop {
        debug_assert!(b > 0 && b + e > 0 && b <= original && b + e <= original);
        debug_assert_eq!(b * (m - d) + (b + e) * d, original);
        if x < width {
            debug_assert!((0..original).contains(&c));
            return Some(c as u64);
        }
        if d == 0 {
            return None;
        }
        if 2 * d > m {
            // Mirror the residue while preserving the target. k = 1 + n - k'.
            x = m + width - 1 - x;
            d = m - d;
            (c, b, e) = (c + e, b + e, -e);
        }
        // Seek among wraps only. At wrap t+1 the parent n is a + jump*t - k'.
        let a = (m - x + d - 1) / d;
        let jump = (m + d - 1) / d;
        (c, b, e) = (c + b * a + e, b * jump + e, -b);
        (x, d, m, width) = (x - m + a * d, jump * d - m, d, width.min(d));
    }
}

/// Arithmetic only. The horizon may be wider than any representable world.
#[derive(Clone, Copy, Debug)]
pub struct Orbit {
    pub x: u64,
    pub d: u64,
    pub m: u64,
    pub len: u64,
}

impl Orbit {
    pub fn phase(self, i: u64) -> u64 {
        (self.x + (i % self.m) * self.d) % self.m
    }

    pub fn observe(self, x: u64) -> u16 {
        if x < self.len {
            MET
        } else {
            MISS
        }
    }

    pub fn next(self, x: u64) -> u64 {
        if x + self.d < self.m {
            x + self.d
        } else {
            x + self.d - self.m
        }
    }

    pub fn tail(self, mut x: u64) -> u16 {
        let mut h = 0;
        for _ in 0..K {
            h = append(h, self.observe(x));
            x = self.next(x);
        }
        h
    }

    // A word starting on this orbit is accepted exactly when its fourth
    // phase, reflected if necessary, falls in the single interval [lo, hi).
    fn word(self) -> Option<u64> {
        let (q, len, mut d) = (self.m as i64, self.len as i64, self.d as i64);
        let mut x = self.phase(3) as i64;
        if 2 * d > q {
            x = (q + len - 1 - x) % q;
            d = q - d;
        }
        let gap = q - len;
        let (a, b) = if q >= 4 * d {
            (2 * d, len)
        } else if q >= 3 * d {
            (d, 3 * d - gap)
        } else {
            (3 * d - q, 2 * d - gap)
        };
        let lo = a.max(len - d);
        let hi = b.min(len).min(q - 2 * d);
        if lo >= hi {
            return None;
        }
        first(if x < lo { x + q - lo } else { x - lo }, d, q, hi - lo)
    }

    pub fn skip(self, mut history: u16, n: u64) -> Stop {
        let mut x = self.x;
        // The first five words may cross a change in the certified inputs.
        for used in 1..=n.min(K - 1) {
            history = append(history, self.observe(x));
            if notice(history) {
                return Stop {
                    used,
                    history,
                    wake: true,
                };
            }
            x = self.next(x);
        }
        if n < K {
            return Stop {
                used: n,
                history,
                wake: false,
            };
        }
        if self.d == 0 || self.len == self.m {
            return Stop {
                used: n,
                history: append(history, self.observe(x)),
                wake: false,
            };
        }
        let hit = self.word().filter(|&i| i <= n - K);
        let used = hit.map_or(n, |i| i + K);
        Stop {
            used,
            history: self.tail(self.phase(used - K)),
            wake: hit.is_some(),
        }
    }
}
