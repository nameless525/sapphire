// Continuous projected clearances. Lengths in mm, time in gameplay ticks.
// The eye and board sit at X=2 m and X=10 m. Y is vertical, +Z actor right.
pub const MAX: usize = 8;
pub const BASE: i64 = 8000;
pub const EYE: [i64; 2] = [1650, 2000];

#[derive(Clone, Copy, Debug, Default)]
pub struct Panel {
    pub center: [i16; 2],
    pub half: [i16; 2],
    pub velocity: [i16; 2],
    pub gear: [i16; 2], // one common scalar in [-1,1] per panel
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Scene {
    pub horizon: u16,
    pub dwell: u16,
    pub left: u16,
    pub right: u16,
    pub board: Panel,
    pub count: usize,
    pub slits: [(u16, Panel); MAX],
}

impl Scene {
    pub fn valid(&self) -> bool {
        fn positive(p: Panel) -> bool {
            p.half[0] > 0 && p.half[1] > 0
        }
        if self.dwell == 0 || self.dwell > self.horizon || !positive(self.board) || self.count > MAX
        {
            return false;
        }
        let mut prev = 2000;
        for &(x, p) in &self.slits[..self.count] {
            if x <= prev || x >= 10000 || !positive(p) {
                return false;
            }
            prev = x;
        }
        true
    }

    // u in 1/127 mm after clipping the 180 mm head against the two rails.
    pub fn shift(&self, q: i8) -> i64 {
        assert!(q != -128);
        (380 * i64::from(q)).clamp(-127 * i64::from(self.left), 127 * i64::from(self.right))
    }
}

// A moving projected interval has center time
// (a + b*u + board*g0 + slit*gj)/speed and half duration m/speed.
// For speed zero the same numerator must stay strictly between -m and m.
#[derive(Clone, Copy, Default)]
struct Row {
    id: usize, // 0 timeline, then Y,Z for each aperture
    a: i64,
    b: i64,
    board: i64,
    slit: i64,
    m: i64,
    speed: i64,
}

impl Row {
    fn project(board: Panel, i: usize, x: u16, slit: Panel, k: usize) -> Row {
        let depth = i64::from(x) - 2000;
        let back = BASE - depth;
        let delta = |p: i16, s: i16| depth * i64::from(p) - BASE * i64::from(s);
        let v = delta(board.velocity[k], slit.velocity[k]);
        let dir = if v > 0 { -1 } else { 1 };
        Row {
            id: 1 + 2 * i + k,
            a: dir * (back * EYE[k] + delta(board.center[k], slit.center[k])),
            b: if k == 1 { dir * back } else { 0 },
            board: dir * depth * i64::from(board.gear[k]),
            slit: -dir * BASE * i64::from(slit.gear[k]),
            m: -delta(board.half[k], slit.half[k]),
            speed: v.abs(),
        }
    }

    fn owner(self) -> usize {
        (self.id + 1) / 2
    }
}

// The two possible end/start orders combine into a single strict inequality
// |a + b*u| + rate*D < width. Parts shared by both rows must cancel FIRST.
#[derive(Clone, Copy)]
struct Bound {
    a: i64,
    b: i64,
    width: i64,
    rate: i64,
}

impl Bound {
    fn pair(i: Row, j: Row) -> Self {
        let (s, t) = (i.speed, j.speed);
        let board = i.board * t - j.board * s;
        let (p, q) = (i.slit * t, j.slit * s);
        let play = board.abs()
            + if i.owner() == j.owner() {
                (p - q).abs()
            } else {
                p.abs() + q.abs()
            };
        Self {
            a: i.a * t - j.a * s,
            b: i.b * t - j.b * s,
            width: i.m * t + j.m * s - play,
            rate: s * t,
        }
    }
}

fn constraints(
    scene: &Scene,
    start: u16,
    stop: u16,
    mut visit: impl FnMut(Bound, Row, Row) -> bool,
) -> bool {
    assert!(scene.valid());
    assert!(start <= stop && stop - start >= scene.dwell && stop <= scene.horizon);
    let mut rows = [Row::default(); 1 + 2 * MAX];
    rows[0] = Row {
        a: i64::from(stop) + i64::from(start),
        m: i64::from(stop) - i64::from(start),
        speed: 2,
        ..Row::default()
    }; // closed [start,stop]
    let mut len = 1;
    for (i, &(x, slit)) in scene.slits[..scene.count].iter().enumerate() {
        for axis in 0..2 {
            let r = Row::project(scene.board, i, x, slit, axis);
            if r.speed == 0 {
                if !visit(Bound::pair(r, rows[0]), r, rows[0]) {
                    return false;
                }
                continue;
            }
            // Include each interval against itself. Its own duration can bind.
            rows[len] = r;
            len += 1;
            for &prev in &rows[..len] {
                if !visit(Bound::pair(r, prev), r, prev) {
                    return false;
                }
            }
        }
    }
    true
}

pub type Band = (i8, i8);
pub const ROW_STORAGE: usize = std::mem::size_of::<[Row; 1 + 2 * MAX]>();

// Intersect directly on the PX1 lattice. A saturated end of the sweep can
// contribute many raw controls, including one beyond the geometric interval.
pub fn solve(scene: &Scene) -> Option<Band> {
    inside(scene, 0, scene.horizon)
}

fn inside(scene: &Scene, start: u16, stop: u16) -> Option<Band> {
    let (mut lo, mut hi) = (-127, 127);
    let (left, right) = (scene.shift(lo), scene.shift(hi));
    let pass = constraints(scene, start, stop, |c, _, _| {
        // Widen before multiplying duration. All pair determinants fit i64.
        let m = i128::from(c.width) - i128::from(scene.dwell) * i128::from(c.rate);
        if m <= 0 {
            return false;
        }
        let a = if c.b < 0 { -c.a } else { c.a };
        let b = c.b.abs();
        if b == 0 {
            return i128::from(a.abs()) < m;
        }
        let l = 127 * (-m - i128::from(a));
        let h = 127 * (m - i128::from(a));
        let first = i128::from(b * left);
        let last = i128::from(b * right);
        if l >= last || h <= first {
            return false;
        }
        // Each dividing numerator is now bracketed by the two stops.
        if l >= first {
            lo = lo.max(((l as i64).div_euclid(380 * b) + 1) as i8);
        }
        if h <= last {
            hi = hi.min((-(-h as i64).div_euclid(380 * b) - 1) as i8);
        }
        lo <= hi
    });
    pass.then_some((lo, hi))
}

// Author diagnostic. A limiting pair also constructs one physical gear
// setting attaining the bound. Time is stored as num / (127 * den).
#[derive(Clone, Copy, Debug)]
pub struct Limit {
    pub num: i128,
    pub den: i128,
    pub strict: bool,
    pub pair: [usize; 2],
    pub gear: [i8; MAX + 1],
}

impl Limit {
    pub fn admits(&self, dwell: u16) -> bool {
        let need = i128::from(dwell) * 127 * self.den;
        self.num > need || (self.num == need && !self.strict)
    }
}

pub fn limit(scene: &Scene, q: i8) -> Limit {
    let shift = scene.shift(q);
    let mut best = Limit {
        num: 127 * i128::from(scene.horizon),
        den: 1,
        strict: false,
        pair: [0; 2],
        gear: [0; MAX + 1],
    };
    constraints(scene, 0, scene.horizon, |c, i, j| {
        let center = 127 * i128::from(c.a) + i128::from(c.b * shift);
        let gap = 127 * i128::from(c.width) - center.abs();
        if c.rate == 0 && gap > 0 {
            return true;
        }
        let num = gap.max(0);
        let den = i128::from(c.rate.max(1));
        // Omit the common factor 127 on both sides to keep this in i128.
        if num * best.den <= best.num * den {
            let sign = if center < 0 { -1 } else { 1 };
            let mut gear = [0; MAX + 1];
            gear[0] = (sign * (i.board * j.speed - j.board * i.speed)).signum() as i8;
            if i.owner() == j.owner() {
                gear[i.owner()] = (sign * (i.slit * j.speed - j.slit * i.speed)).signum() as i8;
            } else {
                gear[i.owner()] = (sign * i.slit * j.speed).signum() as i8;
                if j.id != 0 {
                    gear[j.owner()] = (-sign * j.slit * i.speed).signum() as i8;
                }
            }
            best = Limit {
                num,
                den,
                strict: true,
                pair: [i.id, j.id],
                gear,
            };
        }
        num > 0
    });
    best
}

#[path = "blackout.rs"]
pub mod blackout;
#[path = "repair.rs"]
pub mod repair;
#[path = "stream.rs"]
pub mod stream;
