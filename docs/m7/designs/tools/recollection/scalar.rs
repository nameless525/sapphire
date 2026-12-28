//! Two controls. Walk the compatible trailing pairs directly, or iterate
//! the monotone forecast equation. Both walk candidate proofs in order.

use super::tape::{Answer, Error, Outcome, Tape};

pub(super) const UNKNOWN: usize = 2;

// Bit (2*x+y) names pair xy. Extend by z and retain the suffix yz
// only if the majority xyz matches the report (or it was withheld).
const fn transitions() -> [[u8; 16]; 3] {
    let mut table = [[0u8; 16]; 3];
    let mut set = 0;
    while set < 16 {
        let mut xyz = 0usize;
        while xyz < 8 {
            if set & (1 << (xyz >> 1)) != 0 {
                let sign = (xyz.count_ones() >= 2) as usize;
                table[sign][set] |= 1 << (xyz & 3);
                table[UNKNOWN][set] |= 1 << (xyz & 3);
            }
            xyz += 1;
        }
        set += 1;
    }
    table
}

pub(super) const STEP: [[u8; 16]; 3] = transitions();

pub(super) fn pairs(t: Tape) -> Outcome {
    t.validate()?;
    let mut set = 15;
    let mut forced = 0;
    for j in 0..t.length {
        let bit = 1u64 << j;
        let sign = if t.released & bit == 0 {
            UNKNOWN
        } else {
            usize::from(t.cross & bit != 0)
        };
        set = STEP[sign][set as usize];
        if set == 0 {
            return Err(Error::Contradiction);
        }
        if set == 1 || set == 8 {
            forced |= bit;
        }
    }
    walk(t, forced)
}

pub(super) fn iterate(t: Tape) -> Outcome {
    t.validate()?;
    if t.length < 4 {
        return Ok(Answer::default());
    }
    let (a, b) = t.links();
    let mut forced = b & (a << 2);
    if forced == 0 {
        return Ok(Answer::default());
    }
    loop {
        if a & (forced << 1) != 0 {
            return Err(Error::Contradiction);
        }
        let next = b & ((a | forced) << 2);
        if next == forced {
            return walk(t, forced);
        }
        forced = next;
    }
}

fn walk(t: Tape, forced: u64) -> Outcome {
    let mut basis = 0;
    if forced != 0 && (forced >> (t.length - 1)) != 0 {
        let (a, b) = t.links();
        let mut p = 1u64 << (t.length - 1);
        let mut on_lane = p;
        while p & b != 0 {
            p >>= 2;
            // One more paid on-lane premise already precludes an improvement.
            if basis != 0 && p & t.heard == 0 {
                break;
            }
            on_lane |= p;
            if p & a != 0 {
                let proof = on_lane | (p >> 1);
                if (p >> 1) & t.heard != 0 {
                    basis = proof;
                    break;
                }
                if basis == 0 {
                    basis = proof;
                }
            }
        }
    }
    Ok(Answer {
        forced,
        basis,
        needed: basis & !t.heard,
    })
}
