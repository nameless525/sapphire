//! Every referenced byte lies inside the charged bank, including its final guard.
use super::{Aabb, F};

#[cfg(test)]
pub fn scalar_bound(b: &Aabb, q: &F) -> i32 {
    (0..24)
        .map(|i| {
            let d = i32::from(q[i]) - i32::from(q[i].clamp(b.lo[i], b.hi[i]));
            d * d
        })
        .sum()
}

pub fn unpack(b: &Aabb, row: &[u8; 32]) -> Option<F> {
    let mut bits = 0;
    let widths = b.widths();
    let mut out = [0; 24];
    for (i, v) in out.iter_mut().enumerate() {
        let w = widths[i];
        let p = bits / 8;
        let x = (u16::from_le_bytes([row[p], row[p + 1]]) >> (bits % 8)) & ((1u16 << w) - 1);
        bits += usize::from(w);
        if x > (b.hi[i] - b.lo[i]) as u16 {
            return None;
        }
        *v = b.lo[i] + x as i8;
    }
    if bits % 8 != 0 && row[bits / 8] >> (bits % 8) != 0 {
        return None;
    }
    Some(out)
}

#[inline(always)]
pub fn bound(b: &Aabb, q: &F) -> i32 {
    let mut s = 0;
    for (i, &x) in q.iter().enumerate() {
        let d = i32::from(x) - i32::from(x.max(b.lo[i]).min(b.hi[i]));
        s += d * d;
    }
    s
}

#[derive(Clone, Copy)]
struct Group {
    shift: [u8; 8],
    mask: [u8; 8],
    target: [i8; 8],
    pos: usize,
}

impl Group {
    #[inline(always)]
    fn new(b: &Aabb, q: &F, base: usize, pos: &mut usize) -> Self {
        let mut g = Self {
            pos: *pos / 8,
            shift: [0; 8],
            mask: [0; 8],
            target: [0; 8],
        };
        for j in 0..8 {
            let i = base + j;
            let width = 8 - (b.hi[i] - b.lo[i]).leading_zeros();
            g.shift[j] = (*pos - g.pos * 8) as u8;
            g.mask[j] = ((1u16 << width) - 1) as u8;
            g.target[j] = q[i] - b.lo[i];
            *pos += width as usize;
        }
        g
    }
    #[inline(always)]
    fn score(&self, row: &[u8; 32]) -> i32 {
        let n = self.pos;
        let chunk = u64::from_le_bytes(row[n..n + 8].try_into().unwrap());
        let mut sum = 0;
        for j in 0..8 {
            let v = (chunk >> self.shift[j]) as u8 & self.mask[j];
            let d = self.target[j] as i32 - v as i32;
            sum += d * d;
        }
        sum
    }
}
pub struct Plan {
    a: Group,
    b: Group,
    c: Group,
}
impl Plan {
    #[inline(always)]
    pub fn new(b: &Aabb, q: &F) -> Self {
        let mut pos = 0;
        Self {
            a: Group::new(b, q, 0, &mut pos),
            b: Group::new(b, q, 8, &mut pos),
            c: Group::new(b, q, 16, &mut pos),
        }
    }
    #[inline(always)]
    pub fn score(&self, row: &[u8; 32]) -> i32 {
        self.a.score(row) + self.b.score(row) + self.c.score(row)
    }
}

// Distance to the product of two intervals on each axis. At most one
// term is positive for a given axis, and all i7 differences fit i8.
#[inline(always)]
pub fn split_bound(c: &super::Clip, q: &F) -> i32 {
    let mut s = 0;
    for (i, &x) in q.iter().enumerate() {
        let outside = (c.bb.lo[i] - x).max(x - c.bb.hi[i]);
        let inside = (x - c.gap.lo[i]).min(c.gap.hi[i] - x);
        let d = i32::from(0.max(inside).max(outside));
        s += d * d;
    }
    s
}
