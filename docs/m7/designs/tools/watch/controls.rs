//! Standalone controls for the differential and optional timing experiment.
use crate::motif::{append, notice, Orbit, Rule, Stop, K, MET, MISS};

// Signed absolute time, actual interval intersection, a six-element history
// and a separate predicate. Include any visit in progress at the left edge.
pub fn physical(rule: Rule, start: u64, history: u16, n: u64) -> Stop {
    let mut signs: [u16; 6] = std::array::from_fn(|i| (history >> (2 * (5 - i))) & 3);
    let period = i128::from(rule.q);
    let duration = i128::from(rule.h);
    let phase = i128::from(rule.b);
    let mut visit = phase + (i128::from(start) - phase).div_euclid(period) * period;
    let mut used = 0;
    let mut wake = false;
    for i in 0..n {
        let open = i128::from(start) + i128::from(i) * i128::from(rule.p);
        let close = open + i128::from(rule.w);
        while visit + duration <= open {
            visit += period;
        }
        let mut at = visit;
        let mut met = false;
        while at < close {
            if close.min(at + duration) - open.max(at) >= i128::from(rule.r) {
                met = true;
                break;
            }
            at += period;
        }
        signs.rotate_left(1);
        signs[5] = if met { MET } else { MISS };
        used = i + 1;
        if signs[3..] == [MET, MISS, MISS] && signs[..4].iter().filter(|&&s| s == MET).count() >= 3
        {
            wake = true;
            break;
        }
    }
    Stop {
        used,
        history: signs.into_iter().fold(0, |h, s| 4 * h + s),
        wake,
    }
}

// Alternative recursion unwinds the wraps, without the affine register update.
pub fn recursive(mut x: u64, mut d: u64, m: u64, len: u64) -> Option<u64> {
    if x < len {
        return Some(0);
    }
    if d == 0 {
        return None;
    }
    if 2 * d > m {
        x = m + len - 1 - x;
        d = m - d;
    }
    let step = (d - m % d) % d;
    let k = recursive((x + step) % d, step, d, len.min(d))?;
    Some(((k + 1) * m - x).div_ceil(d))
}

// General six-symbol partition. Classify every cell by its first integer
// and seek the earliest reachable one. No single-interval assumption.
pub fn partition(o: Orbit, mut history: u16, n: u64) -> Stop {
    let Orbit { x, d, m, len } = o;
    let mut phase = x;
    for used in 1..=n.min(K - 1) {
        history = append(history, o.observe(phase));
        if notice(history) {
            return Stop {
                used,
                history,
                wake: true,
            };
        }
        phase = o.next(phase);
    }
    if n < K {
        return Stop {
            used: n,
            history,
            wake: false,
        };
    }
    if d == 0 || len == m {
        return Stop {
            used: n,
            history: append(history, o.observe(phase)),
            wake: false,
        };
    }
    let mut cuts = [0; 2 * K as usize + 2];
    cuts[1] = m;
    let mut offset = 0;
    for pair in cuts[2..].chunks_exact_mut(2) {
        pair[0] = offset;
        pair[1] = (offset + len) % m;
        offset = if offset < d {
            offset + m - d
        } else {
            offset - d
        };
    }
    cuts.sort_unstable();
    let limit = n - K + 1;
    let mut best = limit;
    for pair in cuts.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if a < b && notice(o.tail(a)) {
            if let Some(i) = recursive(if x < a { x + m - a } else { x - a }, d, m, b - a) {
                best = best.min(i);
            }
        }
    }
    let used = if best < limit { best + K } else { n };
    Stop {
        used,
        history: o.tail(o.phase(used - K)),
        wake: best < limit,
    }
}

pub fn linear(o: Orbit, mut history: u16, n: u64) -> Stop {
    let mut phase = o.x;
    for i in 0..n {
        history = append(history, o.observe(phase));
        if notice(history) {
            return Stop {
                used: i + 1,
                history,
                wake: true,
            };
        }
        phase = o.next(phase);
    }
    Stop {
        used: n,
        history,
        wake: false,
    }
}

// Skip constant runs and truncate at a full period plus the five-watch seam.
pub fn runs(o: Orbit, mut history: u16, n: u64) -> Stop {
    let Orbit { x, d, m, len } = o;
    let mut limit = n;
    if n > m {
        let (mut a, mut b) = (m, d);
        while b > 0 {
            (a, b) = (b, a % b);
        }
        limit = n.min(m / a + K - 1);
    }
    let mut used = 0;
    let mut phase = x;
    while used < limit {
        let value = o.observe(phase);
        let end = if d == 0 || len == m {
            limit
        } else if d <= m / 2 {
            used + (if phase < len { len - phase } else { m - phase }).div_ceil(d)
        } else {
            used + (if phase < len {
                phase + 1
            } else {
                phase + 1 - len
            })
            .div_ceil(m - d)
        }
        .min(limit);
        for i in used..end.min(used + K) {
            history = append(history, value);
            if notice(history) {
                return Stop {
                    used: i + 1,
                    history,
                    wake: true,
                };
            }
        }
        used = end;
        phase = o.phase(end);
    }
    if used < n {
        history = o.tail(o.phase(n - K));
    }
    Stop {
        used: n,
        history,
        wake: false,
    }
}
