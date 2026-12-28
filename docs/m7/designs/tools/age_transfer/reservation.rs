//! Proposed local pressure test. The existing WS5, save and prediction
//! admission owners remain mandatory. No grant is issued by this module.
use crate::age::{Overflow, Pair, Plan, Stage, SPANS};
use crate::masked::Patch;
use crate::snapshot::{Cut, Frozen, Stream, WINDOW};
use crate::{Check, EDGES, K, LOG, STRIPE, WIDE};
use std::mem::size_of;

const TICK: usize = 10_240;
const PEAK: usize = 3_072;
const SAVE_WORK: usize = 1_536;
const PAYLOADS: usize = 15;
const DEDICATED: usize = 7;

// Explicit data buffers. Charge controls, compiler copies, stack, sink,
// map edits, validated projections and independently trusted records too.
const _: () = assert!(
    3 * size_of::<Plan>()
        + size_of::<Stage>()
        + size_of::<Patch>()
        + 2 * LOG
        + 2 * K * size_of::<Overflow>()
        + 2 * K * size_of::<u32>()
        + K * size_of::<Pair>()
        + 64
        + 32
        + SPANS
        + K
        <= PEAK
);
const _: () = assert!(size_of::<Frozen>() + SAVE_WORK == DEDICATED * STRIPE);
const READER: usize = size_of::<Cut>() + size_of::<Plan>() + 2 * K * size_of::<u32>();
const _: () =
    assert!(READER + WINDOW + SPANS <= SAVE_WORK && READER + size_of::<Stream>() <= SAVE_WORK);

pub(crate) enum Change<'a> {
    Held,
    Incompatible,
    Paired(&'a Plan),
}

#[derive(Clone, Copy)]
pub(crate) enum Capture {
    Idle,
    Shared,
    Dedicated { depth: usize, other: usize },
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Route {
    Held,
    Direct,
    Drain,
    ExistingPolicy,
    Inverse { record: usize, writes: [u64; 4] },
}

/// 'other_peak' includes the 16 B frame. Supply an ordinary quote only
/// after proving that direct route eligible and cheaper in this workload.
/// An active age capture must see every crossing until it is drained.
pub(crate) fn assess(
    change: Change<'_>,
    wide: usize,
    other_peak: usize,
    cheaper_direct: Option<usize>,
    capture: Capture,
) -> Check<Route> {
    let p = match change {
        Change::Held => return Ok(Route::Held),
        Change::Incompatible => {
            return Ok(match capture {
                Capture::Idle => Route::ExistingPolicy,
                _ => Route::Drain,
            })
        }
        Change::Paired(p) => p,
    };
    demand!(
        !p.pairs().is_empty() && wide <= WIDE && other_peak >= 16,
        "missing age costs"
    );
    match capture {
        Capture::Shared => return Ok(Route::Drain),
        Capture::Dedicated { depth, other } => {
            demand!(depth <= EDGES && other <= PAYLOADS, "save accounting");
            if depth == EDGES || other > PAYLOADS - DEDICATED {
                return Ok(Route::Drain);
            }
        }
        Capture::Idle => {
            if let Some(direct) = cheaper_direct {
                demand!(direct > 0, "missing direct cost");
                if matches!(direct.checked_add(other_peak), Some(n) if n<=TICK) {
                    return Ok(Route::Direct);
                }
            }
        }
    }
    if other_peak > TICK - PEAK {
        return Ok(Route::ExistingPolicy);
    }
    Ok(Route::Inverse {
        record: 8 + 12 * p.pairs().len(),
        writes: p.writes(wide)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn competing_owners_and_overflow() {
        let t = crate::fixture::straight(true, true);
        let p = t.bind();
        let preview = |other, offer, save| assess(Change::Paired(&p), WIDE, other, offer, save);
        let full = Capture::Dedicated { depth: 7, other: 8 };
        let ok = Route::Inverse {
            record: LOG,
            writes: p.writes(WIDE).unwrap(),
        };
        assert_eq!(preview(7168, None, full), Ok(ok));
        assert_eq!(preview(7169, None, full), Ok(Route::ExistingPolicy));
        for save in [
            Capture::Shared,
            Capture::Dedicated { depth: 8, other: 8 },
            Capture::Dedicated { depth: 7, other: 9 },
            Capture::Dedicated {
                depth: 0,
                other: 12,
            },
        ] {
            assert_eq!(preview(7168, Some(1), save), Ok(Route::Drain));
            assert_eq!(
                assess(Change::Held, WIDE, 7168, None, save),
                Ok(Route::Held)
            );
        }
        assert_eq!(preview(9000, Some(1240), Capture::Idle), Ok(Route::Direct));
        assert_eq!(
            preview(9000, Some(1241), Capture::Idle),
            Ok(Route::ExistingPolicy)
        );
        assert_eq!(
            preview(usize::MAX, Some(1), Capture::Idle),
            Ok(Route::ExistingPolicy)
        );
        assert!(preview(16, Some(0), Capture::Idle).is_err());
        assert!(preview(15, None, Capture::Idle).is_err());
        for save in [
            Capture::Dedicated { depth: 9, other: 0 },
            Capture::Dedicated {
                depth: 0,
                other: 16,
            },
        ] {
            assert!(preview(16, None, save).is_err());
        }
    }
}
