//! One frozen, periodic 32² plane. Row-major prepared input, quarter-resolution
//! wind and two banks of 16² obligations. No allocator on the numerical path.

pub type Plane = [i8; 1024];
pub type Wind = [[i8; 2]; 256];
pub type Sources<'a> = &'a [(usize, i16)];

// The benchmark passes a prepared row-major plane. The paired capacity
// control reads the opening directly from constants and 8x8 payloads.
pub trait Frozen {
    fn sample(&self, i: usize) -> i8;
    fn copy_to(&self, stage: &mut Plane);
}

impl Frozen for Plane {
    #[inline(always)]
    fn sample(&self, i: usize) -> i8 {
        self[i]
    }
    fn copy_to(&self, stage: &mut Plane) {
        *stage = *self;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mask([u16; 16]);
const _: () = assert!(std::mem::size_of::<Mask>() == 32);

impl Mask {
    pub const EMPTY: Self = Self([0; 16]);
    pub const FULL: Self = Self([!0; 16]);

    fn include(&mut self, cell: usize) {
        self.0[cell >> 6] |= 1 << ((cell >> 1) & 15);
    }

    pub fn merge(&mut self, later: Self) {
        for (to, bits) in self.0.iter_mut().zip(later.0) {
            *to |= bits;
        }
    }

    // External invalidation. A changed flow can affect the OTHER faces of
    // a neighboring donor, even when all four changed-block densities hold.
    pub fn gust(&mut self, block: usize) {
        let y = block / 16;
        let bit = 1u16 << (block & 15);
        let across = bit | bit.rotate_left(1) | bit.rotate_right(1);
        for row in [(y + 15) & 15, y, (y + 1) & 15] {
            self.0[row] |= across;
        }
    }

    pub fn count(self) -> u32 {
        self.0.iter().map(|r| r.count_ones()).sum()
    }

    #[inline(always)]
    fn donors(&self, y: usize) -> u16 {
        let row = self.0[y];
        row | row.rotate_left(1)
            | row.rotate_right(1)
            | self.0[(y + 15) & 15]
            | self.0[(y + 1) & 15]
    }

    pub fn donor_count(self) -> u32 {
        (0..16).map(|y| self.donors(y).count_ones()).sum()
    }

    pub fn including(mut self, writes: Sources) -> Self {
        for &(i, _) in writes {
            self.include(i);
        }
        self
    }

    // True if the two-by-two block containing i needs a new result.
    #[inline(always)]
    fn due(&self, i: usize) -> bool {
        self.0[i / 64] >> ((i / 2) & 15) & 1 != 0
    }

    fn changes(&self, old: &impl Frozen, new: &Plane, axial: bool) -> Self {
        let mut next = Self::EMPTY;
        for (y, &row) in self.0.iter().enumerate() {
            let mut bits = row;
            while bits != 0 {
                let x = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let i = y * 64 + x * 2;
                let [a, b, c, d] = [i, i + 1, i + 32, i + 33].map(|j| old.sample(j) != new[j]);
                if a | b | c | d {
                    if axial {
                        // Only two of a cell's four faces leave its block.
                        let bit = 1u16 << x;
                        next.0[y] |= bit
                            | if a | c { bit.rotate_right(1) } else { 0 }
                            | if b | d { bit.rotate_left(1) } else { 0 };
                        if a | b {
                            next.0[(y + 15) & 15] |= bit;
                        }
                        if c | d {
                            next.0[(y + 1) & 15] |= bit;
                        }
                    } else {
                        next.0[y] |= 1 << x;
                    }
                }
            }
        }
        if axial {
            return next;
        }
        // D26 separable 3x3 dilation. Keep the horizontal result frozen.
        let rows = next.0.map(|r| r | r.rotate_left(1) | r.rotate_right(1));
        Self(std::array::from_fn(|y| {
            rows[(y + 15) & 15] | rows[y] | rows[(y + 1) & 15]
        }))
    }
}

// A cooked stream grouped in cell order. Occurrences within a group stay
// in input order, even when they sum to zero. Clamp only the final value.
pub fn sources(grid: &mut Plane, mut writes: Sources) {
    while let Some(&(i, _)) = writes.first() {
        let mut value = i32::from(grid[i]);
        while let Some(&(cell, delta)) = writes.first() {
            if i != cell {
                break;
            }
            value += i32::from(delta);
            writes = &writes[1..];
        }
        grid[i] = value.clamp(-127, 127) as i8;
    }
}

#[inline(always)]
fn face(a: i8, b: i8) -> i16 {
    ((i16::from(a) + i16::from(b)) >> 1).clamp(-64, 64)
}

// The asymmetric interval comes from rounding an odd face sum toward
// minus infinity. Both facts use the same two reductions over the grid.
pub fn limits(wind: &Wind) -> (i16, bool) {
    let (lo, hi) = wind
        .iter()
        .flatten()
        .fold((127i8, -127i8), |(lo, hi), &v| (lo.min(v), hi.max(v)));
    (
        (-i16::from(lo)).max(i16::from(hi)).min(64),
        lo >= -66 && hi <= 67,
    )
}

// Necessary and sufficient for universal stationarity on this closed
// domain. This proves only transport identity. Sources still have to run.
pub fn still(grid: &Plane, speed: i16) -> bool {
    if speed < 2 {
        return true;
    }
    let (lo, hi) = grid
        .iter()
        .fold((127i8, -127i8), |(lo, hi), &q| (lo.min(q), hi.max(q)));
    lo >= 124 || hi <= -124 || (-i16::from(lo)).max(i16::from(hi)) * speed < 128
}

// In the two sparse variants a bit has different meanings. DESTINATIONS
// reads a halo but writes only scheduled blocks. DONORS writes all reached
// endpoints and tracks where the next possible donors can be.
const ALL: u8 = 0;
const DESTINATIONS: u8 = 1;
const DONORS: u8 = 2;
const HOLES: u8 = 3;

#[inline(always)]
fn distribute<const COVER: u8, const LIMIT: bool>(
    old: &impl Frozen,
    new: &mut Plane,
    due: &Mask,
    next: &mut Mask,
    i: usize,
    neighbors: [usize; 4],
    speeds: [i16; 4],
) {
    let q = i16::from(old.sample(i));
    let amount = q.abs();
    if amount < 2 {
        if COVER == HOLES {
            // Too small to emit, but still able to receive.
            next.include(i);
        }
        return;
    }
    let mut requests = speeds.map(|speed| amount * speed.max(0) >> 7);
    if LIMIT {
        let total: i16 = requests.iter().sum();
        if total > amount {
            // Every request, including one to a full or sleeping receiver,
            // participates before room is tested. Products are at most 8001.
            for request in &mut requests {
                *request = *request * amount / total;
            }
        }
    }
    let mut apply = |j: usize, packet: i8| {
        if COVER != DESTINATIONS || due.due(j) {
            new[j] += packet;
            // The final write always sees the final value. A temporary
            // crossing can schedule a harmless extra block for one visit.
            if (COVER == DONORS && new[j].unsigned_abs() >= 2) || (COVER == HOLES && new[j] < 124) {
                next.include(j);
            }
        }
    };
    let mut out = 0i8;
    for (receiver, ask) in neighbors.into_iter().zip(requests) {
        if ask != 0 {
            let room = (127 - q.signum() * i16::from(old.sample(receiver))) >> 2;
            let sent = (q.signum() * ask.min(room)) as i8;
            out += sent;
            apply(receiver, sent);
        }
    }
    apply(i, -out);
}

// Each cell has exactly one interior and one exterior face on each axis.
fn stream<const COVER: u8, const LIMIT: bool>(
    old: &impl Frozen,
    new: &mut Plane,
    wind: &Wind,
    due: &Mask,
) -> Mask {
    let mut next = Mask::EMPTY;
    for y in 0..16 {
        let mut donors = match COVER {
            ALL => !0u16,
            DONORS => due.0[y],
            DESTINATIONS | HOLES => due.donors(y),
            _ => unreachable!(),
        };
        while donors != 0 {
            let x = donors.trailing_zeros() as usize;
            donors &= donors - 1;
            let m = y * 16 + x;
            let i = y * 64 + x * 2;
            // The extra read ring often contains whole blocks that can
            // receive but cannot emit. No wind load is needed for those.
            if COVER == DESTINATIONS
                && [i, i + 1, i + 32, i + 33]
                    .into_iter()
                    .all(|j| old.sample(j).unsigned_abs() < 2)
            {
                continue;
            }
            let [u, v] = wind[m];
            let east = face(u, wind[y * 16 + ((x + 1) & 15)][0]);
            let west = -face(u, wind[y * 16 + ((x + 15) & 15)][0]);
            let south = face(v, wind[(m + 16) & 255][1]);
            let north = -face(v, wind[(m + 240) & 255][1]);
            let (hx, hy) = (face(u, u), face(v, v));
            let left = y * 64 + ((i + 31) & 31);
            let right = y * 64 + ((i + 2) & 31);
            let up = (i + 992) & 1023;
            let down = (i + 64) & 1023;
            let mut send = |cell, near, speeds| {
                distribute::<COVER, LIMIT>(old, new, due, &mut next, cell, near, speeds);
            };
            send(i, [i + 1, left, i + 32, up], [hx, west, hy, north]);
            send(i + 1, [i, right, i + 33, up + 1], [-hx, east, hy, north]);
            send(i + 32, [i + 33, left + 32, i, down], [hx, west, -hy, south]);
            send(
                i + 33,
                [i + 32, right + 32, i + 1, down + 1],
                [-hx, east, -hy, south],
            );
        }
    }
    next
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Limiter,
    Dense,
    Weather,
    Square,
    Axial,
    Donors,
    Holes,
}

// Inputs are signed samples and macro winds normalized to [-127,127].
// Caller keeps captured obligations on failure. A successful result is
// still private and must be joined with all later invalidations.
pub fn visit(
    mode: Mode,
    old: &impl Frozen,
    new: &mut Plane,
    wind: &Wind,
    mut due: Mask,
    writes: Sources,
) -> Mask {
    assert!(writes.len() <= 64 && writes.windows(2).all(|w| w[0].0 <= w[1].0));
    due = due.including(writes);
    old.copy_to(new);
    if mode == Mode::Limiter {
        stream::<ALL, true>(old, new, wind, &Mask::FULL);
        sources(new, writes);
        return Mask::FULL;
    }
    if matches!(mode, Mode::Dense | Mode::Weather) {
        due = Mask::FULL;
    }
    if due == Mask::EMPTY {
        return Mask::EMPTY;
    }
    if matches!(mode, Mode::Donors | Mode::Holes) {
        // Between two cells at +124 or above every face is blocked.
        // A nonzero packet must touch a hole. Read one ring of donors.
        let next = if mode == Mode::Donors {
            stream::<DONORS, true>(old, new, wind, &due)
        } else {
            stream::<HOLES, true>(old, new, wind, &due)
        };
        sources(new, writes);
        return next.including(writes);
    }
    if due == Mask::FULL {
        let (speed, bounded) = limits(wind);
        if matches!(mode, Mode::Axial | Mode::Weather) && still(new, speed) {
            if writes.is_empty() {
                return if mode == Mode::Weather {
                    Mask::FULL
                } else {
                    Mask::EMPTY
                };
            }
        } else if bounded {
            stream::<ALL, false>(old, new, wind, &due);
        } else {
            stream::<ALL, true>(old, new, wind, &due);
        }
    } else {
        stream::<DESTINATIONS, true>(old, new, wind, &due);
    }
    sources(new, writes);
    if matches!(mode, Mode::Dense | Mode::Weather) {
        return Mask::FULL;
    }
    // Retirement is due even on exact cancellation.
    due.changes(old, new, mode == Mode::Axial).including(writes)
}
