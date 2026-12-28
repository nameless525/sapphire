//! A complete axis of consecutive trials for one maker. Oldest at bit zero.
//! A zero in released leaves both signs possible. Projection, verification,
//! willingness and actual receipt are upstream of this arithmetic.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tape {
    pub length: u32,
    pub released: u64,
    pub cross: u64,
    pub heard: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Answer {
    /// Bit j iff the prefix through j determines the next ordinary majority.
    /// Its sign is cross[j]. It says nothing about a voluntary override.
    pub forced: u64,
    /// Premises for the final prefix only. Empty for an open forecast.
    pub basis: u64,
    /// Members of basis that still need a fresh report.
    pub needed: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidTape,
    Contradiction,
}

pub type Outcome = Result<Answer, Error>;

impl Tape {
    pub(super) fn validate(self) -> Result<(), Error> {
        if self.length > 64
            || (self.length < 64 && self.released >> self.length != 0)
            || (self.cross | self.heard) & !self.released != 0
        {
            return Err(Error::InvalidTape);
        }
        Ok(())
    }

    // A and B mark the *later* of two known opposite signs.
    pub(super) fn links(self) -> (u64, u64) {
        let flip = |distance| {
            self.released & (self.released << distance) & (self.cross ^ (self.cross << distance))
        };
        (flip(1), flip(2))
    }

    pub fn analyze(self) -> Outcome {
        self.solve::<true>()
    }

    pub(super) fn solve<const EARLY: bool>(self) -> Outcome {
        self.validate()?;
        if self.length < 4 {
            return Ok(Answer::default());
        }
        let (a, b) = self.links();
        // Every proof needs an A followed by B. If neither parity
        // has such a start there can be no forecast or contradiction.
        if EARLY && b & (a << 2) == 0 {
            return Ok(Answer::default());
        }
        // Recurrence T[j] = A[j] or (B[j] and T[j-2]). On either parity,
        // digit pair (A|B, A) generates, propagates or kills exactly that
        // carry. Set intervening digits to (1, 0) to pass it through.
        const EVEN: u64 = u64::MAX / 3;
        const ODD: u64 = !EVEN;
        let x = a | b;
        let even_sum = (x | ODD).wrapping_add(a & EVEN);
        let odd_sum = (x | EVEN).wrapping_add(a & ODD);
        let incoming = ((even_sum & EVEN) | (odd_sum & ODD)) ^ x ^ a;
        let forced = b & incoming;
        if a & (forced << 1) != 0 {
            return Err(Error::Contradiction);
        }

        let top = 1u64 << (self.length - 1);
        let mut basis = 0;
        if forced & top != 0 {
            // Every proof follows B links down this lane, ending in an A
            // link. An A at the first missing B still closes a valid proof.
            let parity = if top & EVEN != 0 { EVEN } else { ODD };
            let lane = parity & (top | (top - 1));
            let barrier = highest(lane & !b); // B is clear at positions 0 and 1
            let stops = a & lane & (top - 1) & !(barrier - 1);
            let mut p = highest(stops);
            // Only the newest stop and the newest stop with a free off-lane
            // endpoint can win. An older stop must save a clause and add none.
            let free = stops & (self.heard << 1);
            if (p >> 1) & self.heard == 0 && free != 0 {
                let q = highest(free);
                if lane & (p - q) & !self.heard == 0 {
                    p = q;
                }
            }
            basis = (lane & !(p - 1)) | (p >> 1);
        }
        Ok(Answer {
            forced,
            basis,
            needed: basis & !self.heard,
        })
    }
}

fn highest(bits: u64) -> u64 {
    1u64 << (63 - bits.leading_zeros())
}
