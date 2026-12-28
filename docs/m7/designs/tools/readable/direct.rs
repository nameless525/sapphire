// A separate, deliberately literal control. Project BOTH board edges against
// both axes of each opening for one actual gear profile, then clip in time.
// Each gear position is measured in thousandths of full travel.
use super::solve::{Scene, MAX};

pub type Gear = [i16; MAX + 1];

#[derive(Clone, Copy, Debug)]
pub struct Time {
    pub num: i64,
    pub den: i64,
    pub closed: bool,
}

impl Time {
    fn at(v: u16) -> Self {
        Self {
            num: i64::from(v),
            den: 1,
            closed: true,
        }
    }
    fn le(self, other: Self) -> bool {
        i128::from(self.num) * i128::from(other.den) <= i128::from(other.num) * i128::from(self.den)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Span {
    pub lo: Time,
    pub hi: Time,
}

impl Span {
    pub fn holds(self, d: u16) -> bool {
        let a = self.lo;
        let b = self.hi;
        let elapsed = i128::from(b.num) * i128::from(a.den) - i128::from(a.num) * i128::from(b.den);
        let need = i128::from(d) * i128::from(a.den) * i128::from(b.den);
        elapsed > need || (elapsed == need && a.closed && b.closed)
    }
}

// The caller has validated the geometry and gear bounds once per scene.
pub fn span(s: &Scene, q: i8, gear: &Gear) -> Option<Span> {
    let right = i64::from(s.right) + 180;
    let left = -i64::from(s.left) - 180;
    let desired = 380 * i64::from(q);
    let head = desired.min((right - 180) * 127).max((left + 180) * 127);
    let eye = [1650 * 127, 2000 * 127 + head];
    let mut lo = Time::at(0);
    let mut hi = Time::at(s.horizon);
    let b = s.board;
    for (i, &(x, slit)) in s.slits[..s.count].iter().enumerate() {
        let x = i64::from(x);
        for (k, &start) in eye.iter().enumerate() {
            for side in [-1, 1] {
                let edge = |c: i16, h: i16, g: i16, play: i16| {
                    1000 * (i64::from(c) + side * i64::from(h)) + i64::from(g) * i64::from(play)
                };
                let mark = edge(b.center[k], b.half[k], b.gear[k], gear[0]);
                let jamb = edge(slit.center[k], slit.half[k], slit.gear[k], gear[i + 1]);
                let hit = (10000 - x) * start * 1000 + (x - 2000) * mark * 127;
                let gap = side * (8000 * 127 * jamb - hit);
                let rate = side
                    * 127000
                    * (8000 * i64::from(slit.velocity[k]) - (x - 2000) * i64::from(b.velocity[k]));
                if rate == 0 {
                    if gap <= 0 {
                        return None;
                    }
                } else if rate > 0 {
                    let t = Time {
                        num: -gap,
                        den: rate,
                        closed: false,
                    };
                    if lo.le(t) {
                        lo = t;
                    }
                } else {
                    let t = Time {
                        num: gap,
                        den: -rate,
                        closed: false,
                    };
                    if t.le(hi) {
                        hi = t;
                    }
                }
                if hi.le(lo) {
                    return None;
                }
            }
        }
    }
    Some(Span { lo, hi })
}

pub fn guaranteed(s: &Scene, q: i8) -> bool {
    let mut g = [0; MAX + 1];
    for mask in 0..(1 << (s.count + 1)) {
        for (i, v) in g[..=s.count].iter_mut().enumerate() {
            *v = if mask & (1 << i) == 0 { -1000 } else { 1000 };
        }
        if !span(s, q, &g).is_some_and(|w| w.holds(s.dwell)) {
            return false;
        }
    }
    true
}

// Literal interval intersection for one observed profile. A closed dwell
// ending on the first dark tick does not count.
pub fn lit(s: &Scene, q: i8, gear: &Gear, dark: &[(u16, u16)]) -> bool {
    let Some(view) = span(s, q, gear) else {
        return false;
    };
    let mut on = 0;
    for (off, next) in dark.iter().copied().chain([(s.horizon, s.horizon)]) {
        let mut w = view;
        let begin = Time::at(on);
        let mut stop = Time::at(off);
        stop.closed = next == off;
        if !begin.le(w.lo) {
            w.lo = begin;
        }
        if !w.hi.le(stop) {
            w.hi = stop;
        } else if !stop.closed && stop.le(w.hi) {
            w.hi.closed = false;
        }
        if w.holds(s.dwell) {
            return true;
        }
        on = next;
    }
    false
}
