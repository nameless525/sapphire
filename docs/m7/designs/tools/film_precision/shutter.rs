//! D13 FM4 scalar arithmetic and Metal fixtures. Equal-weight, finite half taps only.
//! Words use two's complement in units of 2^-24. No host floating arithmetic in Pair.
const SIGN: u32 = 1 << 31;
const ONE: u32 = 1 << 23;
const MAX: u32 = 65504 << 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Pair(u32, u32);

impl Pair {
    fn plus(self, b: Self) -> Self {
        let (lo, carry) = self.0.overflowing_add(b.0);
        Self(lo, self.1.wrapping_add(b.1).wrapping_add(carry as u32))
    }

    fn neg(self) -> Self {
        Self(!self.0, !self.1).plus(Self(1, 0))
    }

    // The first input is a represented half fetched as f32, or a fenced partial.
    // A mean, arbitrary f32 or stale partial is not a legal input.
    fn units(bits: u32) -> Option<Self> {
        let x = bits & !SIGN;
        if x == 0 {
            return Some(Self::default());
        }
        if !((103 << 23)..=(MAX as f32).to_bits()).contains(&x) {
            return None;
        }
        let m = ONE | (x & (ONE - 1));
        let a = match x >> 23 {
            126 => Self(m, 0),
            e if e > 126 => Self(m << (e - 126), m >> (158 - e)),
            e => {
                let k = 126 - e;
                if m & ((1 << k) - 1) != 0 {
                    return None;
                }
                Self(m >> k, 0)
            }
        };
        Some(if bits & SIGN == 0 { a } else { a.neg() })
    }

    // Index in the two words. Treat zero as having index zero.
    fn top(self) -> u32 {
        if self.1 == 0 {
            self.0.checked_ilog2().unwrap_or(0)
        } else {
            32 + self.1.ilog2()
        }
    }

    fn step(self, tap: Self) -> Self {
        let a = self.plus(tap);
        // For negatives, !a gives |a|-1. Its top bit differs only at powers
        // of two, already exact at both widths. Round the signed word itself
        // using the low-bit distance from its floor, even on negative ties.
        let mag = if a.1 & SIGN == 0 { a } else { Self(!a.0, !a.1) };
        let k = mag.top().saturating_sub(23);
        if k == 0 {
            return a;
        }
        assert!(k <= 20);
        let mask = (1 << k) - 1;
        let bias = (mask >> 1) + ((a.0 >> k) & 1);
        let Self(lo, hi) = a.plus(Self(bias, 0));
        Self(lo & !mask, hi)
    }

    fn bits(self) -> u32 {
        if self == Self::default() {
            return 0;
        }
        let sign = self.1 & SIGN;
        let Self(lo, hi) = if sign == 0 { self } else { self.neg() };
        let p = Self(lo, hi).top();
        let m = if p > 23 {
            (lo >> (p - 23)) | (hi << (55 - p))
        } else {
            lo << (23 - p)
        };
        sign | ((103 + p) << 23) | (m & (ONE - 1))
    }
}

// One host word per pass. For d > 1, return ceil(2^32/d), otherwise unused.
pub fn coefficient(n: u32) -> u32 {
    assert!((1..=16).contains(&n));
    let d = n >> n.trailing_zeros();
    if d == 1 { 0 } else { u32::MAX / d + 1 }
}

fn high_product(x: u32, y: u32) -> u32 {
    let (xl, xh) = (x & 65535, x >> 16);
    let (yl, yh) = (y & 65535, y >> 16);
    let a = xh * yl + ((xl * yl) >> 16);
    let b = xl * yh + (a & 65535);
    xh * yh + (a >> 16) + (b >> 16)
}

// Precondition: the sum is a canonical prefix initialized to +0.
fn divide(bits: u32, n: u32) -> u32 {
    assert!((1..=16).contains(&n));
    if bits & !SIGN == 0 {
        return 0;
    }
    let s = n.trailing_zeros();
    let d = n >> s;
    if d == 1 {
        return bits - (s << 23);
    }
    let m = ONE | (bits & (ONE - 1));
    let k = d.ilog2();
    let b = k + u32::from((m << k) < d * ONE);
    // The reduced denominator is odd. No half tie. One unsigned division,
    // <28 bits. Rounding cannot carry because 2^b > d/2.
    let numerator = (m << b) + d / 2;
    let q = numerator / d;
    assert_eq!(high_product(numerator, coefficient(n)), q);
    assert!((ONE..2 * ONE).contains(&q));
    (bits & !(ONE - 1)) - ((s + b) << 23) | (q - ONE)
}

// Independent f32 oracle. Conversion uses only exact scales and <=11-bit inputs.
pub fn half(h: u16) -> Option<f32> {
    let e = (h >> 10) & 31;
    if e == 31 {
        return None;
    }
    let m = (h & 1023) + if e == 0 { 0 } else { 1024 };
    let a = f32::from(m) * f32::from_bits(u32::from(102 + e.max(1)) << 23);
    Some(if h >> 15 == 0 { a } else { -a })
}

pub const FINITE: usize = 63_488;

pub fn fixture(i: usize) -> [u16; 16] {
    if i >= FINITE {
        let mut a = [0x0c00; 16]; // 2^-12
        match (i - FINITE) % 12 {
            0 => a[0] = 0x6c00,                                     // 4096
            1 => a[0] = 0x3c00,                                     // 1
            2 => a[..3].copy_from_slice(&[0x4000, 0x4000, 0x3c00]), // 5 / 3
            3 => a[..3].copy_from_slice(&[0xbc00, 2, 0x8001]),
            4 => a[..3].copy_from_slice(&[0xbc00, 0x8002, 0x8001]),
            5 => a[..3].copy_from_slice(&[0x7bff, 1, 0xfbff]),
            6 => a = [1; 16],
            7 => a = [0x8000; 16],
            8 => a = [0x7bff; 16],
            9 => a = [0xfbff; 16],
            10 => a = std::array::from_fn(|j| if j % 2 == 0 { 1 } else { 0x8001 }),
            _ => a = std::array::from_fn(|j| if j % 2 == 0 { 0x7bff } else { 0xfbff }),
        }
        return a;
    }
    let h = if i < 0x7c00 { i } else { i + 0x400 } as u16;
    let mut a = [h; 16];
    let mut rng = i as u32 + 81;
    for j in 1..16 {
        rng ^= rng << 13;
        rng ^= rng >> 17;
        rng ^= rng << 5;
        a[j] = match i {
            0..8192 => h,
            8192..16384 if j % 4 != 0 => a[j - 1],
            _ => ((rng % 0x7c00) | (rng & 0x8000)) as u16,
        };
    }
    a
}

pub fn verify(row: &[u16]) -> Vec<[u32; 2]> {
    assert!((1..=16).contains(&row.len()));
    let (mut pair, mut sum) = (Pair::default(), 0f32);
    row.iter()
        .enumerate()
        .map(|(i, &h)| {
            let n = (i + 1) as u32;
            let x = half(h).expect("nonfinite half");
            sum += x;
            pair = pair.step(Pair::units(x.to_bits()).unwrap());
            let bits = pair.bits();
            assert_eq!(bits, sum.to_bits(), "{row:x?} at {n}");
            assert_eq!(Pair::units(bits), Some(pair));
            let mean = (sum / n as f32).to_bits();
            assert_eq!(divide(bits, n), mean, "{row:x?} at {n}");
            [bits, mean]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_half_and_every_prefix() {
        for h in 0..=u16::MAX {
            assert_eq!(half(h).is_none(), (h >> 10) & 31 == 31);
            if let Some(x) = half(h) {
                let units = ((h & 1023) as i64 + if h & 0x7c00 == 0 { 0 } else { 1024 })
                    << ((h >> 10) & 31).saturating_sub(1);
                let signed = if h >> 15 != 0 { -units } else { units };
                assert_eq!(
                    Pair::units(x.to_bits()),
                    Some(Pair(signed as u32, (signed >> 32) as u32))
                );
            }
        }
        for i in 0..FINITE + 12 {
            verify(&fixture(i));
        }
    }

    #[test]
    fn every_normalized_significand_and_count() {
        for n in 1..=16 {
            for m in 0..ONE {
                // Alternating signs. Neither the normalization nor the rounding
                // depends on the sign or the initial exponent within this range.
                let bits = (127 << 23) | m | (m << 31);
                assert_eq!(divide(bits, n), (f32::from_bits(bits) / n as f32).to_bits());
            }
        }
    }

    #[test]
    fn adverse_controls() {
        let a = verify(&fixture(FINITE))[15];
        assert_eq!(a, [4096f32.to_bits(), 256f32.to_bits()]);
        let small = half(0x0c00).unwrap();
        assert_eq!(4096f32 + 15. * small, 4096.00390625);
        let b = verify(&fixture(FINITE + 1))[15];
        assert_eq!(
            b,
            [1.003662109375f32.to_bits(), 0.0627288818359375f32.to_bits()]
        );
        // Both inputs round back to the large value in half precision.
        for (x, spacing) in [(1., 1. / 1024.), (4096., 4.)] {
            assert!(small < spacing / 2.);
            assert_eq!((x + small - x) / spacing, if x == 1. { 0.25 } else { 0. });
        }
        assert_eq!(
            verify(&fixture(FINITE + 2))[2],
            [5f32.to_bits(), 0x3fd55555]
        );
        assert_eq!((5f32 * (1f32 / 3.)).to_bits(), 0x3fd55556);
        assert_eq!(verify(&fixture(FINITE + 5))[2], [0, 0]);
        assert_eq!(
            verify(&[0x7bff, 0xfbff, 1])[2][0],
            (2f32.powi(-24)).to_bits()
        );
    }

    #[test]
    fn signed_ties_and_carries() {
        // Odd/even low bit, below and above the binade, across a u32 carry.
        for (row, want) in [
            ([0xbc00, 0x8001, 0], 0xbf800000),
            ([0xbc00, 0x8002, 0x8001], 0xbf800002),
            ([0xbc00, 0x8002, 1], 0xbf800000),
            ([0x3c00, 2, 1], 0x3f800002),
            ([0x5c00, 0x8100, 0x0080], 0x43800000), // 256 - 2^-17 (tie)
        ] {
            assert_eq!(verify(&row)[2][0], want);
        }
        for h in [1, 0x8001, 0x03ff, 0x0400, 0x7bff, 0xfbff, 0x8000] {
            verify(&[h; 16]);
            let mut one = [0; 16];
            one[0] = h;
            verify(&one);
            verify(&std::array::from_fn::<_, 16, _>(|j| {
                h ^ (((j & 1) as u16) << 15)
            }));
        }
    }

    #[test]
    fn reject_illegal_values() {
        for b in [
            1,
            SIGN | 1,
            f32::INFINITY.to_bits(),
            f32::NAN.to_bits(),
            (MAX as f32 + 1.).to_bits(),
            (2f32.powi(-24)).to_bits() + 1,
        ] {
            assert_eq!(Pair::units(b), None);
        }
        for n in [0, 17] {
            assert!(std::panic::catch_unwind(|| divide(0, n)).is_err());
            assert!(std::panic::catch_unwind(|| verify(&vec![1; n as usize])).is_err());
        }
        assert!(std::panic::catch_unwind(|| verify(&[0, 0x7c01])).is_err());
    }
}
