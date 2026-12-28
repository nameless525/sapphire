//! One signed inequality over a closed time window on a moving rail.
//! Intersect the half-open band of legal successor ordinals at each start.
//! Upstream geometry has to fit the coefficient profile before narrowing.
use std::cmp::Ordering;

/// Q(t,k,l) = w0 (1-t)^2 + w1 t(1-t) + w2 t^2
///      + k(1-t) lerp(a0,a1,t) + l t lerp(b0,b1,t)
#[derive(Clone, Copy, Debug)]
pub struct Row {
    pub w: [i64; 3],
    pub a: [i64; 2],
    pub b: [i64; 2],
    pub strict: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Time(pub i64, pub i64);
pub const ZERO: Time = Time(0, 1);
pub const ONE: Time = Time(1, 1);

impl Time {
    fn valid(self) -> bool {
        0 <= self.0 && self.0 <= self.1 && 0 < self.1 && self.1 <= 1 << 31
    }
    fn cmp(self, other: Self) -> Ordering {
        (self.0 * other.1).cmp(&(other.0 * self.1))
    }
    fn sign(self, [a, b]: [i64; 2]) -> i64 {
        (a * (self.1 - self.0) + b * self.0).signum()
    }
}

/// Half-open. Empty if begin >= end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Band {
    pub begin: u16,
    pub end: u16,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Refusal {
    Range,
    ActiveWindow,
    Prefix,
}

#[derive(Default, Debug)]
pub struct Work {
    pub predicates: u32,
    pub pieces: u32,
}

impl Row {
    // With the checks in clip, power coefficients are at most 2^42,
    // endpoint numerators below 2^108 and the vertex expression below 2^87.
    fn accepts(self, k: i64, l: i64, left: Time, right: Time) -> bool {
        let c = self.w[0] + k * self.a[0];
        let mix = self.w[1] + k * self.a[1] + l * self.b[0];
        let last = self.w[2] + l * self.b[1];
        let a = i128::from(c - mix + last);
        let b = i128::from(mix - 2 * c);
        let c = i128::from(c);
        let cut = i128::from(self.strict);
        let at = |time: Time| {
            let u = i128::from(time.0);
            let v = i128::from(time.1);
            (a * u + b * v) * u + c * v * v >= cut
        };
        if !at(left) || !at(right) {
            return false;
        }
        let derivative = |time: Time| 2 * a * i128::from(time.0) + b * i128::from(time.1);
        if a > 0 && derivative(left) < 0 && derivative(right) > 0 {
            return 4 * a * c - b * b >= cut;
        }
        true
    }
    /// Intersect each input row with the complete set of legal successors.
    /// No allocation. A rejected input leaves all rows as received.
    pub fn clip(self, left: Time, right: Time, rows: &mut [Band]) -> Result<Work, Refusal> {
        let n = rows.len();
        if !(1..=257).contains(&n)
            || self.w.iter().any(|x| x.unsigned_abs() > 1 << 40)
            || self
                .a
                .iter()
                .chain(self.b.iter())
                .any(|x| x.unsigned_abs() > 1 << 30)
            || rows.iter().any(|r| usize::from(r.end.max(r.begin)) > n)
        {
            return Err(Refusal::Range);
        }
        if !left.valid() || !right.valid() || left.cmp(right).is_gt() {
            return Err(Refusal::ActiveWindow);
        }
        // The coefficients of k and l each have at most one interior
        // sign change. Preserve both endpoints even for a point window.
        let mut cuts = [left, right, right, right];
        let mut len = 2;
        for [a, b] in [self.a, self.b] {
            if (a < 0) == (b < 0) || a == 0 || b == 0 {
                continue;
            }
            let root = Time(a.abs(), (a - b).abs());
            if !root.cmp(left).is_gt() || !root.cmp(right).is_lt() {
                continue;
            }
            if len == 3 && root.cmp(cuts[1]).is_eq() {
                continue;
            }
            cuts[len] = root;
            let mut j = len;
            while j > 0 && cuts[j].cmp(cuts[j - 1]).is_lt() {
                cuts.swap(j, j - 1);
                j -= 1;
            }
            len += 1;
        }
        let mut work = Work::default();
        for pair in cuts[..len].windows(2) {
            let (u, v) = (pair[0], pair[1]);
            let k_asc = u.sign(self.a) + v.sign(self.a) >= 0;
            let l_asc = u.sign(self.b) + v.sign(self.b) >= 0;
            work.pieces += 1;
            // In oriented order the predicate is nondecreasing in both
            // arguments. j starts just beyond the last column. After at
            // most n successful tests and n failures the piece is done.
            let mut j = n;
            for i in 0..n {
                let k = if k_asc { i } else { n - 1 - i };
                while j > 0 {
                    let l = if l_asc { j - 1 } else { n - j };
                    work.predicates += 1;
                    if !self.accepts(k as i64, l as i64, u, v) {
                        break;
                    }
                    j -= 1;
                }
                let r = &mut rows[k];
                if l_asc {
                    r.begin = r.begin.max(j as u16);
                } else {
                    r.end = r.end.min((n - j) as u16);
                }
            }
        }
        Ok(work)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // Independent homogeneous copositivity over the unsplit active interval.
    // This wider test is for the small fixtures only.
    fn dense(r: Row, k: i64, l: i64, left: Time, right: Time) -> bool {
        let a = i128::from(r.w[0] + k * r.a[0]);
        let b = i128::from(r.w[1] + k * r.a[1] + l * r.b[0]);
        let c = i128::from(r.w[2] + l * r.b[1]);
        let [x, y, u, v] = [left.1 - left.0, left.0, right.1 - right.0, right.0].map(i128::from);
        let p = a * x * x + b * x * y + c * y * y;
        let q = 2 * a * x * u + b * (x * v + y * u) + 2 * c * y * v;
        let s = a * u * u + b * u * v + c * v * v;
        let cut = i128::from(r.strict);
        p >= cut && s >= cut && (q >= 0 || 4 * p * s - q * q >= cut)
    }
    #[test]
    fn both_derivative_signs_reverse() {
        let r = Row {
            w: [69, 1165, -6],
            a: [287, -131],
            b: [-170, 210],
            strict: true,
        };
        let mut rows = [Band { begin: 0, end: 17 }; 17];
        let stats = r.clip(ZERO, ONE, &mut rows).unwrap();
        assert_eq!(stats.pieces, 3);
        assert_eq!((rows[0].begin, rows[0].end), (1, 12));
        assert_eq!((rows[1].begin, rows[1].end), (1, 17));
        assert!(!dense(r, 0, 12, ZERO, ONE));
        for t in [ZERO, Time(1, 2), ONE] {
            assert!(dense(r, 0, 12, t, t));
        }
        assert!(!dense(r, 0, 12, Time(1, 7), Time(1, 7)));
    }
    #[test]
    fn clips_the_whole_grid() {
        let mut rng = 474u32;
        let mut random = || {
            rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
            i64::from((rng >> 16) % 129) - 64
        };
        for case in 0..180 {
            let r = Row {
                w: [random(), random(), random()],
                a: [random(), random()],
                b: [random(), random()],
                strict: case % 2 == 0,
            };
            let mut time = || {
                let denominator = 65 + random();
                Time((64 + random()) % (denominator + 1), denominator)
            };
            let [mut a, mut b] = [time(), time()];
            if a.cmp(b).is_gt() {
                std::mem::swap(&mut a, &mut b);
            }
            if case % 9 == 0 {
                a = ZERO;
                b = ONE;
            } else if case % 7 == 0 {
                a = b;
            }
            let n = 1 + case % 19;
            let mut rows = [Band {
                begin: 0,
                end: n as u16,
            }; 19];
            let s = r.clip(a, b, &mut rows[..n]).unwrap();
            assert!(s.pieces <= 3 && s.predicates <= 2 * n as u32 * s.pieces);
            for (i, row) in rows.iter().enumerate().take(n) {
                for j in 0..n {
                    assert_eq!(
                        dense(r, i as i64, j as i64, a, b),
                        (row.begin..row.end).contains(&(j as u16))
                    );
                }
            }
        }
    }
    #[test]
    fn exact_tangent_and_bounds() {
        let mut rows = [Band { begin: 0, end: 257 }; 257];
        let mut r = Row {
            w: [1, -2, 1],
            a: [0; 2],
            b: [0; 2],
            strict: false,
        };
        r.clip(ZERO, ONE, &mut rows).unwrap();
        assert_eq!(rows[0].end, 257);
        assert_eq!(rows[0].begin, 0);
        r.strict = true;
        r.clip(ZERO, ONE, &mut rows).unwrap();
        assert!(rows[0].begin >= rows[0].end);
        r.w = [1 << 40, -(1 << 40), 1 << 40];
        r.a = [1 << 30, -(1 << 30)];
        r.b = [-(1 << 30), 1 << 30];
        rows.fill(Band { begin: 0, end: 257 });
        r.clip(Time(1, 1 << 31), Time((1 << 31) - 1, 1 << 31), &mut rows)
            .unwrap();
        assert!(rows.iter().all(|r| r.begin == 0 && r.end == 257));
        let previous = rows;
        assert_eq!(
            r.clip(ONE, ZERO, &mut rows).unwrap_err(),
            Refusal::ActiveWindow
        );
        for bad in [
            Time(-1, 2),
            Time(1, 0),
            Time(0, 0),
            Time(i64::MIN, i64::MIN),
            Time(0, (1 << 31) + 1),
        ] {
            assert_eq!(
                r.clip(bad, ONE, &mut rows).unwrap_err(),
                Refusal::ActiveWindow
            );
        }
        assert_eq!(r.clip(ZERO, ONE, &mut []).unwrap_err(), Refusal::Range);
        assert_eq!(
            r.clip(ZERO, ONE, &mut [Band { begin: 0, end: 0 }; 258])
                .unwrap_err(),
            Refusal::Range
        );
        let mut malformed = [Band { begin: 0, end: 1 }, Band { begin: 3, end: 0 }];
        let prev = malformed;
        assert_eq!(
            r.clip(ZERO, ONE, &mut malformed).unwrap_err(),
            Refusal::Range
        );
        assert_eq!(malformed, prev);
        r.b[0] -= 1;
        assert_eq!(r.clip(ZERO, ONE, &mut rows).unwrap_err(), Refusal::Range);
        r.b[0] += 1;
        r.w[0] = i64::MIN;
        assert_eq!(r.clip(ZERO, ONE, &mut rows).unwrap_err(), Refusal::Range);
        assert_eq!(rows, previous);
    }

    #[test]
    fn coincident_roots_and_closed_points() {
        for strict in [false, true] {
            let row = Row {
                w: [0; 3],
                a: [-1, 2],
                b: [2, -4],
                strict,
            };
            let base = [Band { begin: 1, end: 3 }; 4];
            for (a, b, parts) in [
                (ZERO, ONE, 2),
                (Time(2, 6), Time(1, 3), 1),
                (Time(1, 3), ONE, 1),
                (ZERO, Time(1, 3), 1),
                (ONE, ONE, 1),
                (ZERO, ZERO, 1),
            ] {
                let mut rows = base;
                assert_eq!(row.clip(a, b, &mut rows).unwrap().pieces, parts);
                for (k, band) in rows.into_iter().enumerate() {
                    for l in 0..4 {
                        assert_eq!(
                            (band.begin..band.end).contains(&l),
                            (1..3).contains(&l) && dense(row, k as i64, i64::from(l), a, b)
                        );
                    }
                }
            }
        }
    }
}
