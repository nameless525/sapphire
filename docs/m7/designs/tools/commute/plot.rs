//! Consume committed C++ phase-12 cuts in world time. The tape carries
//! evidence for one immutable harvest order, never a dispatch permission.
use crate::{DAY, START};
use world::polities_society_camp::{Lc5Cohort44, Lc5Cut};
use world::worldscale_fields_econ::orchard_bloom_v1;

const Q: u32 = 65_536;
pub const CUTS: usize = (28 * DAY / 100) as usize;
const RECORD: usize = 83;
pub const WIDTH: usize = CUTS * RECORD;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Plot {
    pub ordinal: usize,
    pub sold: u32,
    pub ceiling: u8,
    pub blooms: u32,
    pub expiry: u64,
    fresh: [[u32; 4]; 4],
    cover: u8,
}

impl Plot {
    pub fn founding() -> Self {
        let mut fresh = [[0; 4]; 4];
        fresh[0][2] = 6 * Q;
        fresh[1][2] = 3 * Q;
        Self {
            ordinal: 0,
            sold: 0,
            ceiling: 0,
            blooms: 0,
            expiry: START + 100,
            fresh,
            cover: 1,
        }
    }

    // A pollinating plot has a site for a previously authorized worker.
    // The ceiling neither creates fruit nor transfers it.
    pub fn permits(&self, at: u64) -> bool {
        self.ordinal > 0 && self.expiry - 100 <= at && at < self.expiry && self.ceiling != 0
    }

    fn close(&self, raw: &[u8], sale: bool) -> Option<Self> {
        let n = self.ordinal + 1;
        if raw.len() != RECORD || n > CUTS {
            return None;
        }
        let word = |i| u32::from_le_bytes(raw[i..i + 4].try_into().unwrap());
        let time = |i| u64::from_le_bytes(raw[i..i + 8].try_into().unwrap());
        let season = u16::from_le_bytes(raw[76..78].try_into().unwrap());
        let sold = word(78);
        if time(60) != self.expiry
            || time(68) != self.expiry + 100
            || usize::from(season) != n
            || sold != if n == 1 && sale { 3 * Q } else { 0 }
        {
            return None;
        }
        let mut due = [0; 10];
        due[0] = time(68);
        let cut = Lc5Cut {
            roster: &[(1, 128)],
            slot: 0,
            season,
            due_sec: &due,
            expected_due_sec: self.expiry + 100,
            totals: std::array::from_fn(|i| word(44 + 4 * i)),
            capacities: [8 * Q; 4],
        };
        let lc = Lc5Cohort44::decode(&raw[..44], &cut)?;
        let lanes = lc.lanes(&cut)?;
        // Independent W9 transition for the two featured-only populations.
        let mut expected = self.fresh;
        let bloom = n % 2 == 1;
        if bloom {
            for lane in &mut expected {
                lane[2] += lane[3];
                lane[3] = 0;
            }
        }
        expected[0][2] = expected[0][2].checked_sub(sold)?;
        let enough = expected[0][2] >= 4 * Q;
        let healthy = bloom && enough && expected[1][2] >= 3 * Q;
        let ceiling = if healthy {
            (expected[0][2] / (2 * Q)) as u8
        } else {
            0
        };
        let cover = if enough {
            (self.cover + 1).min(2)
        } else {
            self.cover.saturating_sub(1)
        };
        if bloom {
            let lane = &mut expected[usize::from(!healthy)];
            let rate = if enough { 65_536 } else { -65_536 };
            let next = orchard_bloom_v1(lane[2], 8 * Q, rate)?;
            lane[3] = next.saturating_sub(lane[2]);
            lane[2] = next.min(lane[2]);
        }
        if expected != lanes
            || lc.encode(&cut)?[..] != raw[..44]
            || raw[82] != ceiling
            || lc.flags != (cover | (u8::from(healthy) << 7))
        {
            return None;
        }
        Some(Self {
            ordinal: n,
            sold: self.sold + sold / Q,
            ceiling,
            blooms: self.blooms + u32::from(healthy),
            expiry: time(68),
            fresh: lanes,
            cover,
        })
    }

    pub fn advance(&mut self, tape: &[u8], sale: bool, through: u64) -> Result<(), &'static str> {
        if tape.len() != WIDTH
            || through < self.expiry - 100
            || through > START + 28 * DAY
            || (self.ordinal > 0 && sale != (self.sold != 0))
        {
            return Err("plot input or horizon");
        }
        let mut next = *self;
        while next.expiry <= through {
            let off = next.ordinal * RECORD;
            next = next
                .close(&tape[off..off + RECORD], sale)
                .ok_or("invalid orchard cut")?;
        }
        *self = next;
        Ok(())
    }
}

pub fn controls(protect: &[u8], cut: &[u8]) {
    let mut open = Plot::founding();
    let original = open;
    assert!(open.advance(cut, false, START + 100).is_err());
    assert_eq!(open, original);
    let mut bad = protect.to_vec();
    let at = START + 4 * DAY + 1500;
    let off = 3470 * RECORD;
    for byte in &mut bad[off..off + RECORD] {
        *byte ^= 1;
    }
    assert!(open.advance(&bad, false, at).is_err());
    assert_eq!(open, original);
    open.advance(protect, false, at - 1).unwrap();
    assert!(!open.permits(at));
    open.advance(protect, false, at).unwrap();
    assert!(open.permits(at) && !open.permits(at + 100));
    assert!(open.advance(protect, true, at + 100).is_err());
    for b in off..off + RECORD {
        let mut corrupt = protect[off..off + RECORD].to_vec();
        corrupt[b - off] ^= 1;
        let mut previous = original;
        previous.advance(protect, false, at - 100).unwrap();
        assert!(previous.close(&corrupt, false).is_none());
    }
}
