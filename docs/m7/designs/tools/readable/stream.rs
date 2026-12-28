// Constant-storage competitor. Check one physical lean in linear work by
// streaming only compatible extrema. A failed pair also tells which half
// of the control lattice cannot contain an answer.
use super::{Band, Row, Scene};

#[derive(Clone, Copy)]
struct Edge {
    n: i64, // numerator in 1/127 tick units
    d: i64, // positive
    b: i64, // derivative of n with respect to shift
}

impl Edge {
    fn before(self, rhs: Self) -> bool {
        i128::from(self.n) * i128::from(rhs.d) < i128::from(rhs.n) * i128::from(self.d)
    }
    fn check(self, rhs: Self) -> Result<(), i64> {
        if self.before(rhs) {
            Ok(())
        } else {
            Err(rhs.b * self.d - self.b * rhs.d)
        }
    }
}

#[derive(Clone, Copy)]
struct Ends {
    last: Edge,
    first: Edge,
}

impl Ends {
    fn add(&mut self, other: Self) {
        if self.last.before(other.last) {
            self.last = other.last;
        }
        if other.first.before(self.first) {
            self.first = other.first;
        }
    }
}

fn probe(s: &Scene, q: i8) -> Result<(), i64> {
    let shift = s.shift(q);
    for g0 in [-1, 1] {
        let mut prefix = Ends {
            last: Edge { n: 0, d: 1, b: 0 },
            first: Edge {
                n: 127 * i64::from(s.horizon - s.dwell),
                d: 1,
                b: 0,
            },
        };
        for (i, &(x, slit)) in s.slits[..s.count].iter().enumerate() {
            let mut merged = prefix;
            for g in [-1, 1] {
                let mut current = prefix;
                for k in 0..2 {
                    let r = Row::project(s.board, i, x, slit, k);
                    let a = 127 * (r.a + g0 * r.board + g * r.slit) + shift * r.b;
                    let m = 127 * r.m;
                    if m <= 0 {
                        return Err(0);
                    }
                    let d = r.speed;
                    let b = r.b;
                    if d == 0 {
                        if a >= m {
                            return Err(-b);
                        }
                        if a <= -m {
                            return Err(b);
                        }
                        continue;
                    }
                    let low = Edge { n: a - m, d, b };
                    let high = Edge {
                        n: a + m - 127 * i64::from(s.dwell) * d,
                        d,
                        b,
                    };
                    low.check(high)?;
                    low.check(current.first)?;
                    current.last.check(high)?;
                    current.add(Ends {
                        last: low,
                        first: high,
                    });
                }
                merged.add(current);
            }
            // Never compare these extrema to EACH OTHER. They can come
            // from incompatible assignments of a single gear.
            prefix = merged;
        }
    }
    Ok(())
}

pub fn solve(s: &Scene) -> Option<Band> {
    assert!(s.valid());
    let (mut a, mut b) = (-127i16, 127i16);
    let witness = loop {
        if b < a {
            return None;
        }
        let m = a + (b - a) / 2;
        match probe(s, m as i8) {
            Ok(()) => break m,
            Err(0) => return None,
            Err(d) if d > 0 => a = m + 1,
            Err(_) => b = m - 1,
        }
    };
    let mut yes = witness;
    while a < yes {
        let m = a + (yes - a) / 2;
        if probe(s, m as i8).is_ok() {
            yes = m;
        } else {
            a = m + 1;
        }
    }
    yes = witness;
    while yes < b {
        let m = b - (b - yes) / 2;
        if probe(s, m as i8).is_ok() {
            yes = m;
        } else {
            b = m - 1;
        }
    }
    Some((a as i8, b as i8))
}
