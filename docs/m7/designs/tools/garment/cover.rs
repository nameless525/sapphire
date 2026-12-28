//! A reference rail emitter and two ways to classify complete extents.
use crate::{Check, Cuts, Layer, Sample, B, MAX_DRAWS, Q};

pub fn bits(n: usize) -> u32 {
    u32::MAX >> (32 - n)
}
pub fn interval(l: usize, r: usize) -> u32 {
    (u32::MAX << l) & bits(r + 1)
}

pub fn runs(mut mask: u32, mut emit: impl FnMut(usize, usize)) {
    while mask != 0 {
        let left = mask.trailing_zeros() as usize;
        let length = (mask >> left).trailing_ones() as usize;
        let right = left + length - 1;
        emit(left, right);
        mask &= !interval(left, right);
    }
}

/// Within each run the first anchor starts a carry. Every later set
/// bit either carries it or is itself an anchor. A zero stops it.
#[inline]
pub fn anchored(mask: u32, anchors: u32) -> u32 {
    let hit = mask & anchors;
    let forward = mask.wrapping_add(hit);
    let backward = mask
        .reverse_bits()
        .wrapping_add(hit.reverse_bits())
        .reverse_bits();
    hit | (mask & !(forward & backward))
}

pub fn by_run(mut mask: u32, anchors: u32) -> u32 {
    let mut kept = 0;
    while mask != 0 {
        // Adding the low bit clears the entire first run. Wrap is
        // intentional when this run reaches the high bit.
        let run = mask & !mask.wrapping_add(mask.isolate_lowest_one());
        if run & anchors != 0 {
            kept |= run;
        }
        mask ^= run;
    }
    kept
}

// A precomputed transposition. For each covered interval intersect
// buckets with their lower endpoint >= l and upper endpoint <= h.
#[derive(Clone)]
pub struct Bounds {
    lower: [u32; B],
    upper: [u32; B],
}
impl Bounds {
    pub fn new(s: &Sample) -> Self {
        let mut lower = [0; B];
        let mut upper = [0; B];
        for (i, b) in s.buckets.iter().enumerate() {
            if let Some((lo, hi)) = b.extent {
                lower[lo as usize] |= 1 << i;
                upper[hi as usize] |= 1 << i;
            }
        }
        for i in 1..B {
            lower[B - i - 1] |= lower[B - i];
            upper[i] |= upper[i - 1];
        }
        Self { lower, upper }
    }
    #[inline]
    pub fn safe(&self, cells: u32) -> u32 {
        let mut out = 0;
        runs(cells, |lo, hi| out |= self.lower[lo] & self.upper[hi]);
        out
    }
}

#[derive(Clone)]
pub struct Direct([u32; B]);
impl Direct {
    pub fn new(s: &Sample) -> Self {
        let mut masks = [0; B];
        for (mask, b) in masks.iter_mut().zip(&s.buckets) {
            if let Some((l, h)) = b.extent {
                *mask = interval(l.into(), h.into());
            }
        }
        Self(masks)
    }
    #[inline]
    pub fn safe(&self, cells: u32) -> u32 {
        let mut out = 0;
        for (i, &m) in self.0.iter().enumerate() {
            out |= u32::from(m != 0 && m & !cells == 0) << i;
        }
        out
    }
}

pub fn coverage(s: &Sample, exposure: &[u16; 8]) -> u32 {
    // Monotone cells already include margin and marker calibration.
    // Missing or invalid input (outside 1..=256) disables an axis.
    let cover = |axis: u8, t: &Cuts| {
        let x = exposure[axis as usize];
        let mut m = 0;
        if (1..=Q).contains(&x) {
            for (i, &v) in t.iter().enumerate() {
                m |= u32::from(x <= v) << i;
            }
        }
        m
    };
    let mut mask = 0;
    for layer in &s.layers {
        mask |= match layer {
            Layer::Single(a, t) => cover(*a, t),
            Layer::Pair(a, l, b, r) => cover(*a, l) & cover(*b, r),
        }
    }
    mask
}

// Index ranges are half-open within a chain's common physical index buffer.
#[derive(Copy, Clone, Default, Debug, Eq, PartialEq)]
pub struct Span {
    pub first: u32,
    pub end: u32,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Draws {
    pub spans: [Span; MAX_DRAWS],
    pub used: usize,
    chain: usize,
}

impl Draws {
    pub fn begin(&mut self) {
        self.chain = self.used;
    }
    fn push(&mut self, first: u32, end: u32) -> Check<()> {
        if first == end {
            return Ok(());
        }
        if self.used > self.chain && self.spans[self.used - 1].end == first {
            self.spans[self.used - 1].end = end;
        } else {
            *self.spans.get_mut(self.used).ok_or("draw overflow")? = Span { first, end };
            self.used += 1;
        }
        Ok(())
    }
    pub fn coarse(&mut self, range: Span, required: u64, hidden: u64) -> Check<()> {
        if range.end < range.first || !(range.end - range.first).is_multiple_of(3) || required == 0
        {
            return Err("holder");
        }
        self.begin();
        if required & !hidden != 0 {
            self.push(range.first, range.end)?;
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct RailDraw {
    full: u32,
    ends: [u32; B + 1],
}
impl RailDraw {
    pub fn new(s: &Sample, first: u32) -> Check<Self> {
        if !(1..=B).contains(&s.buckets.len()) {
            return Err("bands");
        }
        let mut ends = [first; B + 1];
        for (i, bucket) in s.buckets.iter().enumerate() {
            ends[i + 1] = ends[i]
                .checked_add(bucket.triangles.checked_mul(3).ok_or("triangle count")?)
                .ok_or("physical end")?;
        }
        Ok(Self {
            full: bits(s.buckets.len()),
            ends,
        })
    }
    pub fn emit(&self, out: &mut Draws, hidden: u32) -> Check<()> {
        let mut result = Ok(());
        runs(self.full & !hidden, |l, r| {
            if result.is_ok() {
                result = out.push(self.ends[l], self.ends[r + 1]);
            }
        });
        result
    }
}
